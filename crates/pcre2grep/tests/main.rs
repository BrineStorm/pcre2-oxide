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

/// `-m` on a file on the standard input. It is read in binary mode, so the
/// lines keep their CRLF, and the file is left right after the last line
/// that was searched.
#[test]
fn a_limit_leaves_the_standard_input_after_the_last_match() {
    use std::io::{Read, Seek};
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join("limit_on_stdin.txt");
    let text = "one\r\ntwo match\r\n\x1athree\r\nfour match\r\nfive\r\n";
    std::fs::write(&path, text).unwrap();
    let mut file = std::fs::File::open(&path).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pcre2grep"))
        .args(["-m1", "match\\r$"])
        .stdin(file.try_clone().unwrap())
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "two match\r\n");
    assert_eq!(output.status.code(), Some(0));
    let start = text.find("\x1athree").unwrap() as u64;
    assert_eq!(file.stream_position().unwrap(), start);
    let mut rest = String::new();
    file.read_to_string(&mut rest).unwrap();
    assert_eq!(rest, text[start as usize..]);
}

/// `--lf` ends the lines that pcre2grep makes with LF, on Windows too,
/// where they end with CRLF without it. The last of `--lf` and `-Z` wins
/// for the lines of file names.
#[test]
fn lf_ends_the_made_lines_with_lf() {
    let output = |args: &[&str]| {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
        std::fs::write(dir.join("lf.txt"), "a\nb\nc\na\n").unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_pcre2grep"))
            .args(args)
            .arg("lf.txt")
            .current_dir(dir)
            .output()
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    let nl = if cfg!(windows) { "\r\n" } else { "\n" };
    assert_eq!(output(&["-c", "a"]), format!("2{nl}"));
    assert_eq!(output(&["--lf", "-c", "a"]), "2\n");
    assert_eq!(output(&["--lf", "-A1", "a"]), "a\nb\n--\na\n");
    assert_eq!(output(&["--lf", "-l", "a"]), "lf.txt\n");
    assert_eq!(output(&["-Z", "--lf", "-l", "a"]), "lf.txt\n");
    assert_eq!(output(&["--lf", "-Z", "-l", "a"]), "lf.txt\0");
    assert_eq!(output(&["--lf", "--output=$0$n", "c"]), "c\n\n");
    let help = output(&["--lf", "--help"]);
    assert!(
        help.contains("\n      --lf ") && !help.contains('\r'),
        "{help}"
    );
}

/// A recursive search skips links without a target and links that lead
/// back to the directory or above it. `-D skip` still reports a file that
/// is not there, and the message has the bytes of its name.
#[cfg(unix)]
#[test]
fn links_that_lead_nowhere_or_back_are_skipped() {
    use std::os::unix::ffi::OsStrExt;
    let top = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("links");
    let dir = top.join("dir");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/a"), "x\n").unwrap();
    for (target, name) in [
        (std::path::Path::new("nowhere"), "broken"),
        (&dir, "self"),
        (&top, "above"),
    ] {
        let link = dir.join(name);
        if std::fs::symlink_metadata(&link).is_err() {
            std::os::unix::fs::symlink(target, link).unwrap();
        }
    }
    let dir = std::fs::canonicalize(&dir).unwrap();
    let name = dir.to_str().unwrap();
    let (stderr, stdout, code) = run(&["-r", "x", name], b"");
    assert_eq!(stderr, "");
    assert_eq!(stdout, format!("{name}/sub/a:x\n"));
    assert_eq!(code, Some(0));

    let output = Command::new(env!("CARGO_BIN_EXE_pcre2grep"))
        .args(["-D", "skip", "x"])
        .arg(std::ffi::OsStr::from_bytes(b"none\xff"))
        .output()
        .unwrap();
    assert_eq!(
        output.stderr,
        b"pcre2grep: Failed to open none\xff: No such file or directory\n"
    );
    assert_eq!(output.status.code(), Some(2));
}

/// A second `-` searches the rest of a file on the standard input that the
/// limit left after its last match.
#[test]
fn a_second_dash_searches_the_rest_after_a_limit() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join("limit_twice_on_stdin.txt");
    std::fs::write(&path, "one\ntwo match\nthree\nfour match\nfive\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pcre2grep"))
        .args(["-m1", "match", "-", "-"])
        .stdin(std::fs::File::open(&path).unwrap())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "(standard input):two match\n(standard input):four match\n"
    );
    assert_eq!(output.status.code(), Some(0));
}

/// A name `-` in a list of files on the standard input searches the rest
/// of it.
#[test]
fn a_dash_in_a_file_list_on_stdin_searches_the_rest() {
    let (stderr, stdout, code) = run(&["--file-list=-", "line"], b"-\nline a\n-\nline b\n");
    assert_eq!(stderr, "");
    assert_eq!(stdout, "(standard input):line a\n(standard input):line b\n");
    assert_eq!(code, Some(0));
}

/// A path in a recursive search fits a buffer of 2048 bytes with its
/// zero. The original on Windows and the system on macOS cannot open such
/// long names at all.
#[cfg(target_os = "linux")]
#[test]
fn a_recursive_name_too_long_for_the_buffer_stops_the_directory() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("long_names");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a"), "x\n").unwrap();
    // The name of the child is the directory, a slash and `a`.
    for (length, fits) in [(2045, true), (2046, false)] {
        let mut name = dir.to_str().unwrap().to_string();
        while name.len() + 2 <= length {
            name.push_str("/.");
        }
        if name.len() < length {
            name.push('/');
        }
        let (stderr, stdout, code) = run(&["-rc", "x", &name], b"");
        if fits {
            assert_eq!((stderr.as_str(), code), ("", Some(0)), "{length}");
            assert!(stdout.ends_with("/a:1\n"), "{stdout}");
        } else {
            assert_eq!(
                (stderr.as_str(), stdout.as_str(), code),
                ("pcre2grep: recursive filename is too long\n", "", Some(2))
            );
        }
    }
}

/// Runs pcre2grep with arguments and a standard input, for its standard
/// error, standard output and exit code. Lines end with LF in both.
fn run(args: &[&str], stdin: &[u8]) -> (String, String, Option<i32>) {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_pcre2grep"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // pcre2grep may exit on a bad option before it reads its input, and then
    // the write fails with a broken pipe.
    if let Err(e) = child.stdin.take().unwrap().write_all(stdin) {
        assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe, "{e}");
    }
    let output = child.wait_with_output().unwrap();
    (
        String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n"),
        String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n"),
        output.status.code(),
    )
}

/// A capture limit may be as large as a 32-bit number.
#[test]
fn a_capture_limit_up_to_32_bits_takes_groups() {
    for limit in ["--om-capture=4294967295", "--om-capture=2147483648"] {
        let (_, stdout, code) = run(&[limit, "-o1", "(x)"], b"x\n");
        assert_eq!((stdout.as_str(), code), ("x\n", Some(0)));
    }
}

/// A number that does not fit the setting of its option ends the program
/// before any search.
#[test]
fn numbers_beyond_their_setting_are_refused() {
    let usage = "Usage: pcre2grep [-AaBCcDdEeFfHhIilLMmNnOoPqrstuUVvwxZ] [long options] [pattern] [files]\n\
                 Type \"pcre2grep --help\" for more information and the long options.\n";
    for (option, name) in [
        ("-o2147483648", "-o"),
        ("--only-matching=3000000000", "--only-matching"),
        ("--om-capture=4294967296", "--om-capture"),
        ("--max-count=2147483648", "--max-count"),
        ("-A2097152K", "-A"),
        ("--heap-limit=4194304K", "--heap-limit"),
        ("--buffer-size=18446744073709551617", "--buffer-size"),
        (
            "--max-buffer-size=18446744073709551616M",
            "--max-buffer-size",
        ),
        ("--buffer-size=18446744073709551615", "--buffer-size"),
    ] {
        let (stderr, stdout, code) = run(&[option, "x"], b"x\n");
        let number = option.trim_start_matches(name).trim_start_matches('=');
        let message = format!("pcre2grep: Out-of-range number \"{number}\" after {name}\n");
        assert_eq!(stderr, message + usage, "{option}");
        assert_eq!((stdout.as_str(), code), ("", Some(2)));
    }
    let (_, stdout, code) = run(&["-A2097151K", "--max-count=2147483647", "x"], b"x\n");
    assert_eq!((stdout.as_str(), code), ("x\n", Some(0)));
}

/// A pattern may be 8192 bytes long, given as an argument or on a line of
/// a file of patterns.
#[test]
fn a_pattern_above_the_limit_is_too_long() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let file = dir.join("long_pattern.txt");
    let too_long = "a".repeat(8193);
    std::fs::write(&file, format!("b\n{too_long}\n")).unwrap();
    let message = "pcre2grep: pattern is too long (limit is 8192 bytes)\n";
    let (stderr, _, code) = run(&[&too_long], b"");
    assert_eq!((stderr.as_str(), code), (message, Some(2)));
    let (stderr, _, code) = run(&["-f", file.to_str().unwrap()], b"");
    assert_eq!((stderr.as_str(), code), (message, Some(2)));
    let (stderr, stdout, code) = run(&[&too_long[1..]], b"x\n");
    assert_eq!((stderr.as_str(), stdout.as_str(), code), ("", "", Some(1)));
}

/// Patterns or names of files read from the standard input leave it at its
/// end, and a search of it then finds nothing to read, nor a count to show.
#[test]
fn the_standard_input_after_patterns_from_it_is_at_its_end() {
    let (_, stdout, code) = run(&["-c", "-f", "-"], b"abc\n");
    assert_eq!((stdout.as_str(), code), ("", Some(1)));
    let (_, stdout, code) = run(&["-L", "-f", "-"], b"abc\n");
    assert_eq!((stdout.as_str(), code), ("", Some(1)));
    let (_, stdout, code) = run(&["-c", "x", "-", "-"], b"x\n");
    assert_eq!((stdout.as_str(), code), ("(standard input):1\n", Some(0)));
}

/// Numbers of options and lines of a file of patterns skip and trim the
/// spaces of `isspace()`, the vertical tab too.
#[test]
fn a_vertical_tab_is_a_space() {
    let (_, stdout, code) = run(&["-A", "\x0b1", "a"], b"a\nb\nc\n");
    assert_eq!((stdout.as_str(), code), ("a\nb\n", Some(0)));
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let file = dir.join("vt_pattern.txt");
    std::fs::write(&file, "a\x0b\n").unwrap();
    let (_, stdout, code) = run(&["-f", file.to_str().unwrap()], b"a\nb\n");
    assert_eq!((stdout.as_str(), code), ("a\n", Some(0)));
}

/// A file of names is read in lines of at most 2047 bytes, the rest of a
/// longer line is the next name, and a name ends at a zero byte.
#[test]
fn names_of_a_file_list_are_lines_of_fgets() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let list = dir.join("fgets_list.txt");
    let found = dir.join("fgets_found.txt");
    std::fs::write(&found, "a\n").unwrap();
    let found = found.to_str().unwrap();
    let long = "x".repeat(2100);
    std::fs::write(&list, format!("{long}\n{found}\0yz\n")).unwrap();
    let option = format!("--file-list={}", list.to_str().unwrap());
    let (stderr, stdout, code) = run(&[&option, "a"], b"");
    let parts: Vec<&str> = stderr.lines().collect();
    assert_eq!(parts.len(), 2);
    assert!(parts[0].contains(&format!(" {}: ", &long[..2047])));
    assert!(parts[1].contains(&format!(" {}: ", &long[2047..])));
    assert_eq!((stdout, code), (format!("{found}:a\n"), Some(2)));
}

/// On Windows the last part of a path for --include and --exclude follows
/// the last `/` alone, and a directory read as a file is first tested as a
/// file that is not regular.
#[cfg(windows)]
#[test]
fn windows_paths_for_inclusion_and_directories_read_as_files() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("incexc");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub").join("found.txt"), "x\n").unwrap();
    let dir = dir.to_str().unwrap().replace('/', "\\");
    let file = format!(r"{dir}\sub\found.txt");
    let (_, stdout, code) = run(&["-l", "--include=^found", "x", &file], b"");
    assert_eq!((stdout.as_str(), code), ("", Some(1)));
    let (_, stdout, code) = run(&["-l", "--include=found", "x", &file], b"");
    assert_eq!((stdout, code), (format!("{file}\n"), Some(0)));
    let slashed = format!("{dir}/sub/found.txt");
    let (_, stdout, code) = run(&["-l", "--include=^found", "x", &slashed], b"");
    assert_eq!((stdout, code), (format!("{slashed}\n"), Some(0)));

    for skipped in ["-Dskip", "--include=nothing", "--exclude=incexc"] {
        let (stderr, _, code) = run(&["-dread", skipped, "x", &dir], b"");
        assert_eq!((stderr.as_str(), code), ("", Some(1)), "{skipped}");
    }
    let (stderr, _, code) = run(&["-dread", "x", &dir], b"");
    assert_eq!(
        (stderr, code),
        (
            format!("pcre2grep: Failed to open {dir}: Permission denied\n"),
            Some(2)
        )
    );
}

/// Names and a pattern outside of the code page, on the command line and
/// from a search of a directory.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn names_and_patterns_in_unicode_work() {
    let name = "\u{43f}\u{440}\u{438}\u{432}\u{435}\u{442} \u{4e2d}\u{6587} \u{1f980}";
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{name}.txt"));
    std::fs::write(&file, format!("one\n{name}\n")).unwrap();
    let dir = dir.to_str().unwrap();
    let (stderr, stdout, code) = run(&["-u", "\u{1f980}$", file.to_str().unwrap()], b"");
    assert_eq!((stderr.as_str(), code), ("", Some(0)));
    assert_eq!(stdout, format!("{name}\n"));
    let (stderr, stdout, code) = run(&["-rl", "\u{4e2d}", dir], b"");
    assert_eq!((stderr.as_str(), code), ("", Some(0)));
    assert!(stdout.ends_with(&format!("{name}.txt\n")), "{stdout}");
}

/// Windows limits a plain path to 260 characters.
#[test]
fn files_with_long_paths_open() {
    let top = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("long_paths");
    let mut dir = top.clone();
    for _ in 0..4 {
        dir.push("d".repeat(90));
    }
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("file.txt");
    std::fs::write(&file, "x\n").unwrap();
    assert!(file.to_str().unwrap().len() > 360);
    for args in [
        ["-c", "x", file.to_str().unwrap()],
        ["-rh", "x", top.to_str().unwrap()],
    ] {
        let (stderr, stdout, code) = run(&args, b"");
        assert_eq!((stderr.as_str(), code), ("", Some(0)), "{args:?}");
        assert!(["1\n", "x\n"].contains(&stdout.as_str()), "{stdout}");
    }
}
