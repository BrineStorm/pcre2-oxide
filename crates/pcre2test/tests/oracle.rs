//! Comparison with the expected output files of the original test suite.
//!
//! The driver runs every test file listed in `FILES` with the 8-bit library
//! and every file listed in `WIDE_FILES` with the 16-bit and the 32-bit one.
//! Its output is compared with the `testoutput` file. A file passes when the
//! outputs are identical. Progress inside a file is counted by tests, where
//! a test is a pattern or a command line with everything up to the next one.
//!
//! `tests/PASSING.txt` records the tests and files that pass. The record only
//! grows. A recorded test that fails makes `cargo test` fail, and new passes
//! are added to the record by the run that finds them. The runs of the wide
//! libraries are recorded under the name of the input file with the width
//! after it, such as `testinput1-16`. The 8-bit files run once more with
//! native code for the patterns that have it, under the name with `-jit`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use pcre2_oxide::raw::compile;
use pcre2test::{run_in_mode, run_native, Mode, Run};

/// The input and expected output files for the 8-bit library without JIT,
/// after the RunTest script of the original.
const FILES: &[(&str, &str)] = &[
    ("testinput1", "testoutput1"),
    // The expected output ends with the messages of `ERROR_LIST`.
    ("testinput2", "testoutput2"),
    ("testinput3", LOCALE_OUTPUTS),
    ("testinput4", "testoutput4"),
    ("testinput5", "testoutput5"),
    ("testinput6", "testoutput6"),
    ("testinput7", "testoutput7"),
    ("testinput8", "testoutput8-8-2"),
    ("testinput9", "testoutput9"),
    ("testinput10", "testoutput10"),
    ("testinput14", "testoutput14-8"),
    ("testinput15", "testoutput15"),
    ("testinput16", "testoutput16"),
    ("testinput18", "testoutput18"),
    ("testinput19", "testoutput19"),
    ("testinput20", "testoutput20"),
    ("testinput21", "testoutput21"),
    ("testinput22", "testoutput22-8"),
    ("testinput24", "testoutput24"),
    ("testinput25", "testoutput25"),
    ("testinput26", "testoutput26"),
    ("testinput27", "testoutput27"),
];

/// The input and expected output files for the 16-bit and the 32-bit
/// library without JIT, after the RunTest script of the original. `{bits}`
/// stands for the width, and `{link}` for the link size that
/// `pcre2test -C linksize` gives, which is 2 in 16 bits and 4 in 32 bits.
/// The files 9, 10, 18 and 19 are for the 8-bit library alone, the files
/// 11, 12 and 13 for the wide ones alone.
const WIDE_FILES: &[(&str, &str)] = &[
    ("testinput1", "testoutput1"),
    ("testinput2", "testoutput2"),
    ("testinput3", LOCALE_OUTPUTS),
    ("testinput4", "testoutput4"),
    ("testinput5", "testoutput5"),
    ("testinput6", "testoutput6"),
    ("testinput7", "testoutput7"),
    ("testinput8", "testoutput8-{bits}-{link}"),
    ("testinput11", "testoutput11-{bits}"),
    ("testinput12", "testoutput12-{bits}"),
    ("testinput13", "testoutput13"),
    ("testinput14", "testoutput14-{bits}"),
    ("testinput15", "testoutput15"),
    ("testinput16", "testoutput16"),
    ("testinput20", "testoutput20"),
    ("testinput21", "testoutput21"),
    ("testinput22", "testoutput22-{bits}"),
    ("testinput24", "testoutput24"),
    ("testinput25", "testoutput25"),
    ("testinput26", "testoutput26"),
    ("testinput27", "testoutput27"),
];

/// The expected outputs of the test of a French locale, one of which must
/// match, as in the RunTest script. They differ where the locales of
/// systems differ.
const LOCALE_OUTPUTS: &str =
    "testoutput3 testoutput3A testoutput3B testoutput3C testoutput3D testoutput3E testoutput3F testoutput3G";

/// The names that the test of a French locale tries, in this order, after
/// the RunTest script. The first one is the Windows name of the French
/// locale with the code page ISO 8859-1 of the expected outputs.
const FRENCH_LOCALES: &[&str] = &["French_France.28591", "fr_FR", "fr_CA", "fr", "french"];

/// The first French locale that the C library has. The C library musl takes
/// any name and knows no letters outside ASCII, so the lower case table must
/// have the small letter for an E with an acute accent.
fn french_locale() -> Option<&'static str> {
    static LOCALE: OnceLock<Option<&str>> = OnceLock::new();
    *LOCALE.get_or_init(|| {
        FRENCH_LOCALES.iter().copied().find(|name| {
            pcre2test::sys::tables_for_locale(name.as_bytes())
                .is_some_and(|tables| tables[0xC9] == 0xE9)
        })
    })
}

/// A file with `fr_FR` replaced by another name of the locale, as the
/// RunTest script edits the input.
fn with_locale(text: &[u8], locale: &str) -> Vec<u8> {
    let mut edited = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.windows(5).position(|window| window == b"fr_FR") {
        edited.extend_from_slice(&rest[..at]);
        edited.extend_from_slice(locale.as_bytes());
        rest = &rest[at + 5..];
    }
    edited.extend_from_slice(rest);
    edited
}

/// How the driver runs a test file.
#[derive(Clone, Copy, PartialEq)]
enum How {
    /// With the engines of a library.
    Library(Mode),
    /// With native code for the 8-bit patterns that the code generator
    /// covers.
    Native,
}

/// The least number of patterns in all files that get native code, on a
/// target that has it. A change that leaves more patterns on the
/// interpreter shows here.
const NATIVE_PATTERNS: usize = 2000;

/// One run of the driver over a test file.
struct Suite {
    /// The name of the run in the record.
    name: String,
    input: &'static str,
    expected: String,
    how: How,
}

/// The runs of all three libraries, in the order of the record.
fn suites() -> Vec<Suite> {
    let mut suites: Vec<Suite> = FILES
        .iter()
        .map(|&(input, expected)| Suite {
            name: input.to_string(),
            input,
            expected: expected.to_string(),
            how: How::Library(Mode::Bits8),
        })
        .collect();
    for (mode, bits, link) in [(Mode::Bits16, "16", "2"), (Mode::Bits32, "32", "4")] {
        suites.extend(WIDE_FILES.iter().map(|&(input, expected)| Suite {
            name: format!("{input}-{bits}"),
            input,
            expected: expected.replace("{bits}", bits).replace("{link}", link),
            how: How::Library(mode),
        }));
    }
    suites.extend(FILES.iter().map(|&(input, expected)| Suite {
        name: format!("{input}-jit"),
        input,
        expected: expected.to_string(),
        how: How::Native,
    }));
    suites
}

/// The error numbers whose messages the RunTest script appends to the
/// output of testinput2 by a second run with the `-error` option.
const ERROR_LIST: &str = "-80,-62,-2,-1,0,100,101,191,300";

const RECORD_WIDTH: usize = 100;

/// The outcome of one test.
#[derive(Debug, PartialEq)]
struct TestResult {
    /// The input line that starts the test.
    line: usize,
    passes: bool,
    /// The first difference from the expected output of a failing test.
    difference: String,
}

/// The outcome of one test file.
struct FileResult {
    /// The whole output is identical to the expected one.
    full: bool,
    tests: Vec<TestResult>,
    /// The patterns that got native code.
    native_patterns: usize,
}

/// The recorded passes of one test file.
#[derive(Clone, Default, PartialEq)]
struct Record {
    full: bool,
    /// Inclusive ranges of input lines. Both ends start a test, and every
    /// test that starts in a range passes.
    ranges: Vec<(usize, usize)>,
}

impl Record {
    fn contains(&self, line: usize) -> bool {
        self.ranges
            .iter()
            .any(|&(first, last)| first <= line && line <= last)
    }
}

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The directory in which the driver opens the files of commands, like the
/// one in which RunTest runs pcre2test. It has a copy of `testbtables` for
/// `#loadtables`, as there.
fn work_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("oracle");
        std::fs::create_dir_all(&dir).expect("a directory for the files of commands");
        let tables = repository_root().join("upstream/testdata/testbtables");
        if tables.is_file() {
            std::fs::copy(&tables, dir.join("testbtables")).expect("a copy of testbtables");
        }
        dir
    })
}

/// Splits into lines that keep their newline, with the offset of each line.
fn lines_with_offsets(bytes: &[u8]) -> Vec<(usize, &[u8])> {
    let mut offset = 0;
    bytes
        .split_inclusive(|&b| b == b'\n')
        .map(|line| {
            let start = offset;
            offset += line.len();
            (start, line)
        })
        .collect()
}

/// Finds the echo of every echoed input line in the expected output. The
/// echoes appear there in input order with result lines in between.
fn align(input: &[u8], actual: &Run, expected: &[u8]) -> Vec<Option<usize>> {
    let input_lines = lines_with_offsets(input);
    let expected_lines = lines_with_offsets(expected);
    let mut next = 0;
    actual
        .echoes
        .iter()
        .map(|echo| {
            let (_, line) = input_lines[echo.line - 1];
            let found = expected_lines[next..]
                .iter()
                .position(|&(_, expected_line)| expected_line == line)?;
            let (offset, _) = expected_lines[next + found];
            next += found + 1;
            Some(offset)
        })
        .collect()
}

/// Describes the first line in which two outputs of a test differ.
fn first_difference(actual: &[u8], expected: &[u8]) -> String {
    let show = |line: Option<&[u8]>| match line {
        Some(line) => format!("{:?}", String::from_utf8_lossy(line)),
        None => "nothing".to_string(),
    };
    let mut actual_lines = actual.split_inclusive(|&b| b == b'\n');
    let mut expected_lines = expected.split_inclusive(|&b| b == b'\n');
    loop {
        let (actual_line, expected_line) = (actual_lines.next(), expected_lines.next());
        if actual_line != expected_line || actual_line.is_none() {
            return format!(
                "expected {}, got {}",
                show(expected_line),
                show(actual_line)
            );
        }
    }
}

/// Runs the driver over an input and compares its output, followed by
/// `appended`, with the expected output.
fn compare(input: &[u8], appended: &[u8], expected: &[u8], how: How) -> FileResult {
    let mut actual = match how {
        How::Library(mode) => run_in_mode(input, work_dir(), mode),
        How::Native => run_native(input, work_dir()),
    };
    // The second run of the RunTest script happens after a clean first one.
    if actual.exit_code == 0 {
        actual.output.extend_from_slice(appended);
    }
    let expected_offsets = align(input, &actual, expected);

    // The output range of each test in both outputs. It runs from the echo
    // of the first line of the test to the echo of the first line of the next
    // test.
    let starts: Vec<usize> = actual
        .test_starts
        .iter()
        .map(|line| {
            actual
                .echoes
                .binary_search_by_key(line, |echo| echo.line)
                .expect("the first line of a test is echoed")
        })
        .collect();

    let tests = starts
        .iter()
        .enumerate()
        .map(|(index, &start)| {
            let next = starts.get(index + 1).copied();
            let actual_start = actual.echoes[start].offset;
            let actual_end = next.map_or(actual.output.len(), |next| actual.echoes[next].offset);
            let actual_part = &actual.output[actual_start..actual_end];
            let expected_start = expected_offsets[start];
            let expected_end = match next {
                Some(next) => expected_offsets[next],
                None => Some(expected.len()),
            };
            let (passes, difference) = match (expected_start, expected_end) {
                (Some(expected_start), Some(expected_end)) => {
                    let expected_part = &expected[expected_start..expected_end];
                    if actual_part == expected_part {
                        (true, String::new())
                    } else {
                        (false, first_difference(actual_part, expected_part))
                    }
                }
                _ => (
                    false,
                    "an input line is absent from the expected output".to_string(),
                ),
            };
            TestResult {
                line: actual.echoes[start].line,
                passes,
                difference,
            }
        })
        .collect();

    FileResult {
        full: actual.exit_code == 0 && actual.output == expected,
        tests,
        native_patterns: actual.native_patterns,
    }
}

/// Groups consecutive passing tests into ranges of input lines.
fn passing_ranges(tests: &[TestResult]) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut open = false;
    for test in tests {
        if test.passes && open {
            ranges.last_mut().expect("a range is open").1 = test.line;
        } else if test.passes {
            ranges.push((test.line, test.line));
        }
        open = test.passes;
    }
    ranges
}

/// Lists what the record promises and the current run does not deliver. With
/// an empty list the passes of the current run cover the record.
fn regressions(name: &str, record: &Record, result: &FileResult) -> Vec<String> {
    let mut found = Vec::new();
    if record.full && !result.full {
        found.push(format!("{name} no longer passes as a whole"));
    }
    // A run that stops early, or that cuts the input into tests differently,
    // loses recorded tests without failing them.
    for &(first, last) in &record.ranges {
        let ends = if first == last {
            vec![first]
        } else {
            vec![first, last]
        };
        for end in ends {
            if !result.tests.iter().any(|test| test.line == end) {
                found.push(format!("{name} line {end} no longer starts a test"));
            }
        }
    }
    for test in &result.tests {
        if !test.passes && record.contains(test.line) {
            found.push(format!("{name} line {}: {}", test.line, test.difference));
        }
    }
    found
}

fn parse_record(text: &str) -> BTreeMap<String, Record> {
    let mut records: BTreeMap<String, Record> = BTreeMap::new();
    for line in text.lines() {
        if line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(name) = words.next() else { continue };
        let record = records.entry(name.to_string()).or_default();
        for word in words {
            if word == "full" {
                record.full = true;
                continue;
            }
            let (first, last) = word.split_once('-').unwrap_or((word, word));
            let range = (
                first.parse().expect("a line number in PASSING.txt"),
                last.parse().expect("a line number in PASSING.txt"),
            );
            record.ranges.push(range);
        }
    }
    records
}

fn format_record(records: &BTreeMap<String, Record>) -> String {
    let mut text = String::from(
        "# Tests of the original suite that pass, by input file. A number is the input line\n\
         # that starts a test. A range covers every test that starts on its lines. The file\n\
         # is written by the oracle test and only grows.\n",
    );
    for suite in suites() {
        let name = &suite.name;
        let Some(record) = records.get(name) else {
            continue;
        };
        if record.full {
            writeln!(text, "{name} full").unwrap();
        }
        let mut line = String::new();
        for &(first, last) in &record.ranges {
            let word = if first == last {
                first.to_string()
            } else {
                format!("{first}-{last}")
            };
            if !line.is_empty() && name.len() + line.len() + word.len() + 1 > RECORD_WIDTH {
                writeln!(text, "{name}{line}").unwrap();
                line.clear();
            }
            write!(line, " {word}").unwrap();
        }
        if !line.is_empty() {
            writeln!(text, "{name}{line}").unwrap();
        }
    }
    text
}

#[test]
fn original_test_suite() {
    let root = repository_root();
    let testdata = root.join("upstream/testdata");
    assert!(
        testdata.is_dir(),
        "upstream/testdata is missing, clone the original as CONTRIBUTING.md describes"
    );
    let record_path = root.join("tests/PASSING.txt");
    let record_text = std::fs::read_to_string(&record_path)
        .expect("tests/PASSING.txt is missing, restore it from the repository");
    let recorded = parse_record(&record_text);

    let mut current = BTreeMap::new();
    let mut lost = Vec::new();
    let mut native_patterns = 0;
    for suite in suites() {
        let name = &suite.name;
        let mut input = std::fs::read(testdata.join(suite.input)).unwrap();
        let mut outputs: Vec<Vec<u8>> = suite
            .expected
            .split(' ')
            .map(|file| std::fs::read(testdata.join(file)).unwrap())
            .collect();
        if suite.input == "testinput3" {
            let Some(locale) = french_locale() else {
                println!("{name}: no French locale, skipped as by RunTest");
                // The record of a system with the locale stays.
                if let Some(record) = recorded.get(name) {
                    current.insert(name.clone(), record.clone());
                }
                continue;
            };
            input = with_locale(&input, locale);
            for output in &mut outputs {
                *output = with_locale(output, locale);
            }
        }
        let appended = match suite.input {
            "testinput2" => pcre2test::error_list(ERROR_LIST).0,
            _ => Vec::new(),
        };
        // The expected output that fits best counts.
        let result = outputs
            .iter()
            .map(|expected| compare(&input, &appended, expected, suite.how))
            .max_by_key(|result| {
                let passing = result.tests.iter().filter(|test| test.passes).count();
                (result.full, passing)
            })
            .unwrap();

        let passing = result.tests.iter().filter(|test| test.passes).count();
        println!(
            "{name}: {passing}/{} tests{}",
            result.tests.len(),
            if result.full { ", full" } else { "" }
        );
        if suite.how == How::Native {
            println!("{name}: {} native patterns", result.native_patterns);
            native_patterns += result.native_patterns;
        }

        if let Some(record) = recorded.get(name) {
            lost.extend(regressions(name, record, &result));
        }
        let record = Record {
            full: result.full,
            ranges: passing_ranges(&result.tests),
        };
        if record != Record::default() {
            current.insert(name.clone(), record);
        }
    }

    assert!(
        lost.is_empty(),
        "{} recorded tests are lost, the first ones are:\n{}",
        lost.len(),
        lost[..lost.len().min(10)].join("\n")
    );

    let has_native = pcre2_oxide_jit::JitExt::jit(&compile(b"a", 0, None).unwrap()).is_ok();
    assert!(
        !has_native || native_patterns >= NATIVE_PATTERNS,
        "only {native_patterns} patterns have native code"
    );

    // Nothing is lost, so the current passes cover the record.
    if current != recorded {
        std::fs::write(&record_path, format_record(&current)).unwrap();
        println!("tests/PASSING.txt grew");
    }
}

fn test(line: usize, passes: bool) -> TestResult {
    TestResult {
        line,
        passes,
        difference: String::new(),
    }
}

#[test]
fn ranges_group_consecutive_passes() {
    let tests = [
        test(3, true),
        test(7, true),
        test(9, false),
        test(12, true),
        test(20, false),
    ];
    assert_eq!(passing_ranges(&tests), [(3, 7), (12, 12)]);
    assert_eq!(passing_ranges(&[]), []);
}

#[test]
fn record_survives_formatting_and_parsing() {
    let mut records = BTreeMap::new();
    records.insert(
        "testinput1".to_string(),
        Record {
            full: true,
            ranges: (0..60).map(|n| (n * 1000, n * 1000 + n % 2)).collect(),
        },
    );
    records.insert(
        "testinput2".to_string(),
        Record {
            full: false,
            ranges: vec![(5, 5)],
        },
    );
    let text = format_record(&records);
    assert!(text.lines().all(|line| line.len() <= RECORD_WIDTH));
    assert!(parse_record(&text) == records);
}

#[test]
fn comparison_counts_tests_by_their_own_output() {
    // The second test differs, the first and the third are identical.
    let input = b"#bogus\n\n#bogus2\n\n#bogus\n";
    let expected = b"#bogus\n** Unknown command: #bogus\n\n#bogus2\nother\n\n#bogus\n** Unknown command: #bogus\n";
    let result = compare(input, b"", expected, How::Library(Mode::Bits8));
    assert_eq!(
        result.tests,
        [
            test(1, true),
            TestResult {
                line: 3,
                passes: false,
                difference: r#"expected "other\n", got "** Unknown command: #bogus2\n""#
                    .to_string(),
            },
            test(5, true),
        ]
    );
    assert!(!result.full);
}

#[test]
fn comparison_tells_repeated_lines_apart() {
    let input = b"#bogus\n#bogus\n";
    let expected = b"#bogus\n** Unknown command: #bogus\n#bogus\n";
    let result = compare(input, b"", expected, How::Library(Mode::Bits8));
    assert!(result.tests[0].passes);
    assert_eq!(
        result.tests[1],
        TestResult {
            line: 2,
            passes: false,
            difference: r#"expected nothing, got "** Unknown command: #bogus\n""#.to_string(),
        }
    );
}

#[test]
fn comparison_fails_a_test_absent_from_the_expected_output() {
    let result = compare(
        b"#bogus\n#other\n",
        b"",
        b"#bogus\n** Unknown command: #bogus\n",
        How::Library(Mode::Bits8),
    );
    assert!(!result.tests[0].passes);
    assert!(!result.tests[1].passes);
}

#[test]
fn appended_output_belongs_to_the_last_test() {
    let input = b"#bogus\n#bogus\n";
    let expected =
        b"#bogus\n** Unknown command: #bogus\n#bogus\n** Unknown command: #bogus\nmore\n";
    let result = compare(input, b"more\n", expected, How::Library(Mode::Bits8));
    assert!(result.full);
    assert!(result.tests.iter().all(|test| test.passes));
    let result = compare(input, b"", expected, How::Library(Mode::Bits8));
    assert!(!result.full);
    assert!(result.tests[0].passes && !result.tests[1].passes);
}

#[test]
fn regressions_cover_failed_lost_and_partial_results() {
    let record = Record {
        full: true,
        ranges: vec![(3, 7), (12, 12)],
    };
    let result = |full, tests| FileResult {
        full,
        tests,
        native_patterns: 0,
    };
    let passing = || vec![test(3, true), test(5, true), test(7, true), test(12, true)];

    assert!(regressions("f", &record, &result(true, passing())).is_empty());
    assert_eq!(
        regressions("f", &record, &result(false, passing())),
        ["f no longer passes as a whole"]
    );

    // A recorded test fails.
    let mut tests = passing();
    tests[1] = TestResult {
        line: 5,
        passes: false,
        difference: "why".to_string(),
    };
    assert_eq!(
        regressions("f", &record, &result(true, tests)),
        ["f line 5: why"]
    );

    // The run stopped before the recorded tests.
    let tests = vec![test(3, true), test(5, true)];
    assert_eq!(
        regressions("f", &record, &result(true, tests)),
        [
            "f line 7 no longer starts a test",
            "f line 12 no longer starts a test",
        ]
    );
}
