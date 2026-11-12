//! The cases of `tests/regressions.txt`, which `maint/regressions.py` writes
//! with the answers of the original.

use pcre2test::fuzz::run_case;
use std::path::Path;

#[test]
fn the_recorded_cases_give_the_answers_of_the_original() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/regressions.txt");
    let text = std::fs::read_to_string(path).expect("tests/regressions.txt is in the repository");
    let mut count = 0;
    let mut failures = Vec::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let (case, expected) = line.split_once('\t').expect("a case and its answer");
        count += 1;
        let answer = run_case(case);
        if answer != expected {
            failures.push(format!(
                "{case}\n  expected {expected}\n  got      {answer}"
            ));
        }
    }
    assert!(count > 0, "the file has cases");
    assert!(
        failures.is_empty(),
        "{} of {count} cases differ, the first ones are:\n{}",
        failures.len(),
        failures[..failures.len().min(5)].join("\n")
    );
}
