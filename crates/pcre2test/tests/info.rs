//! The information about compiled patterns against the output of the
//! original.
//!
//! `tests/original_info.txt` has the header of the compiled form of the
//! patterns whose information the expected output of the original shows.
//! The file is written by `maint/original_listings.py`, which describes its
//! format.

use std::path::Path;

use pcre2_oxide::raw::internal::RealCode;
use pcre2test::{show_info, PatternModifiers};

fn bytes(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digits"))
        .collect()
}

fn hex(field: &str) -> u32 {
    u32::from_str_radix(field, 16).expect("a hexadecimal number")
}

fn number<T: std::str::FromStr>(field: &str) -> T {
    field.parse().ok().expect("a number")
}

#[test]
fn information_matches_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let vectors = std::fs::read_to_string(root.join("tests/original_info.txt"))
        .expect("tests/original_info.txt");
    // A compiled pattern to put the headers of the original into.
    let base = pcre2_oxide::raw::compile(b"a", 0, None).expect("a pattern that compiles");
    let base = base.real_code();

    let mut outputs: Vec<(String, Vec<Vec<u8>>)> = Vec::new();
    let mut checked = 0;
    let mut wrong = Vec::new();
    for vector in vectors.lines() {
        let fields: Vec<&str> = vector.split(' ').collect();
        assert_eq!(fields.len(), 24, "{vector}");
        let file = fields[0];
        if !outputs.iter().any(|(name, _)| name == file) {
            let path = root.join("upstream/testdata").join(file);
            let text = std::fs::read(&path)
                .unwrap_or_else(|_| panic!("{file} is missing, clone the original"));
            let lines = text.split(|&c| c == b'\n').map(<[u8]>::to_vec).collect();
            outputs.push((file.to_string(), lines));
        }
        let lines = &outputs.iter().find(|(name, _)| name == file).unwrap().1;
        let first: usize = number(fields[1]);
        let count: usize = number(fields[2]);
        let mut expected = Vec::new();
        for line in &lines[first - 1..first - 1 + count] {
            expected.extend_from_slice(line);
            expected.push(b'\n');
        }

        let mut re = *base.header;
        re.compile_options = hex(fields[4]);
        re.overall_options = hex(fields[5]);
        re.extra_options = hex(fields[6]);
        re.flags = hex(fields[7]);
        re.limit_heap = number(fields[8]);
        re.limit_match = number(fields[9]);
        re.limit_depth = number(fields[10]);
        re.first_codeunit = number(fields[11]);
        re.last_codeunit = number(fields[12]);
        re.bsr_convention = number(fields[13]);
        re.newline_convention = number(fields[14]);
        re.max_lookbehind = number(fields[15]);
        re.minlength = number(fields[16]);
        re.top_bracket = number(fields[17]);
        re.top_backref = number(fields[18]);
        re.name_entry_size = number(fields[19]);
        re.name_count = number(fields[20]);
        re.optimization_flags = hex(fields[21]);
        re.start_bitmap.copy_from_slice(&bytes(fields[22]));
        let names_and_lists = bytes(fields[23]);
        let names = usize::from(re.name_entry_size) * usize::from(re.name_count);
        let re = RealCode {
            header: &re,
            name_table: &names_and_lists[..names],
            char_lists: &names_and_lists[names..],
            ..base
        };

        let modifiers = PatternModifiers {
            options: hex(fields[3]),
            bsr_set: false,
        };
        let mut printed = Vec::new();
        show_info(&mut printed, re, modifiers);
        checked += 1;
        if printed != expected {
            wrong.push(format!(
                "{file}:{first}\n--- expected\n{}--- printed\n{}",
                String::from_utf8_lossy(&expected),
                String::from_utf8_lossy(&printed)
            ));
        }
    }

    assert!(checked >= 765, "{checked} patterns");
    assert!(
        wrong.is_empty(),
        "the information about {} of {checked} patterns differs, the first ones:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(4)].join("\n")
    );
}
