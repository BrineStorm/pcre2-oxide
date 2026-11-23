//! The listing of compiled patterns against the listings of the original.
//!
//! `tests/original_listings.txt` has the compiled form of the patterns whose
//! listings the expected output of the original shows. The file is written
//! by `maint/original_listings.py`, which describes its format.

use std::path::Path;

use pcre2test::{print_code, Listing};

fn bytes(hex: &str) -> Vec<u8> {
    if hex == "-" {
        return Vec::new();
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex digits"))
        .collect()
}

// The lists of characters in the file have the byte order of the machine
// that wrote it.
#[cfg(target_endian = "little")]
#[test]
fn listings_match_the_original() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let vectors = std::fs::read_to_string(root.join("tests/original_listings.txt"))
        .expect("tests/original_listings.txt");

    let mut outputs: Vec<(String, Vec<Vec<u8>>)> = Vec::new();
    let mut checked = 0;
    let mut wrong = Vec::new();
    for vector in vectors.lines() {
        let fields: Vec<&str> = vector.split(' ').collect();
        let [file, first, count, full, utf, name_entry_size, before, code] = fields[..] else {
            panic!("{vector} is no vector");
        };
        if !outputs.iter().any(|(name, _)| name == file) {
            let path = root.join("upstream/testdata").join(file);
            let text = std::fs::read(&path)
                .unwrap_or_else(|_| panic!("{file} is missing, clone the original"));
            let lines = text.split(|&c| c == b'\n').map(<[u8]>::to_vec).collect();
            outputs.push((file.to_string(), lines));
        }
        let lines = &outputs.iter().find(|(name, _)| name == file).unwrap().1;
        let first: usize = first.parse().expect("a line number");
        let count: usize = count.parse().expect("a count of lines");
        let mut expected = Vec::new();
        for line in &lines[first - 1..first - 1 + count] {
            expected.extend_from_slice(line);
            expected.push(b'\n');
        }

        let before = bytes(before);
        let code = bytes(code);
        let listing = Listing {
            code: &code,
            name_table: &before,
            name_entry_size: name_entry_size.parse().expect("a size"),
            char_lists: &before,
            utf: utf == "1",
        };
        let mut printed = Vec::new();
        print_code(&mut printed, &listing, full == "1");
        checked += 1;
        if printed != expected {
            wrong.push(format!(
                "{file}:{first}\n--- expected\n{}--- printed\n{}",
                String::from_utf8_lossy(&expected),
                String::from_utf8_lossy(&printed)
            ));
        }
    }

    assert!(checked >= 922, "{checked} listings");
    assert!(
        wrong.is_empty(),
        "{} of {checked} listings differ, the first ones:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(3)].join("\n")
    );
}

/// The listing of a code without names and without lists of characters.
fn listing_of(code: &[u8], utf: bool) -> String {
    let listing = Listing {
        code,
        name_table: &[],
        name_entry_size: 0,
        char_lists: &[],
        utf,
    };
    let mut printed = Vec::new();
    print_code(&mut printed, &listing, false);
    String::from_utf8(printed).expect("a listing in ASCII")
}

const END: &str =
    "        End\n------------------------------------------------------------------\n";

#[test]
fn items_that_the_recorded_listings_lack() {
    use pcre2_oxide::raw::internal::{OP_CHAR, OP_END, OP_REFI};

    // A byte that starts no character in UTF mode is shown with a capital
    // letter, and so is a character whose second byte is wrong.
    assert_eq!(
        listing_of(&[OP_CHAR, 0x80, OP_END], true),
        format!("        \\X{{80}}\n{END}")
    );
    assert_eq!(
        listing_of(&[OP_CHAR, 0x80, OP_END], false),
        format!("        \\x{{80}}\n{END}")
    );
    assert_eq!(
        listing_of(&[OP_CHAR, 0xe2, 0x82, OP_CHAR, 0x41, OP_END], true),
        format!("        \\X{{2080}}A\n{END}")
    );
    assert_eq!(
        listing_of(&[OP_CHAR, 0xe2, 0x82, 0xac, OP_CHAR, 0x07, OP_END], true),
        format!("        \\x{{20ac}}\\x07\n{END}")
    );

    // A caseless back reference with flags for its caseless matching.
    assert_eq!(
        listing_of(&[OP_REFI, 0, 1, 0x02, OP_END], false),
        format!("     /i \\g{{1}} 0x02\n{END}")
    );
    assert_eq!(
        listing_of(&[OP_REFI, 0, 1, 0, OP_END], false),
        format!("     /i \\g{{1}}\n{END}")
    );
}

#[cfg(target_endian = "little")]
#[test]
fn damaged_code_gives_a_listing_that_ends() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let vectors = std::fs::read_to_string(root.join("tests/original_listings.txt"))
        .expect("tests/original_listings.txt");
    let print = |code: &[u8], before: &[u8], utf: bool| {
        let listing = Listing {
            code,
            name_table: before,
            name_entry_size: 0,
            char_lists: before,
            utf,
        };
        let mut printed = Vec::new();
        print_code(&mut printed, &listing, true);
        // The offset of the last item stands before its name.
        assert!(printed.ends_with(&END.as_bytes()[4..]));
    };

    // Every tenth pattern, cut off at every length and with every byte
    // changed in turn.
    for vector in vectors.lines().step_by(10) {
        let fields: Vec<&str> = vector.split(' ').collect();
        let utf = fields[4] == "1";
        let before = bytes(fields[6]);
        let code = bytes(fields[7]);
        for length in 0..code.len() {
            print(&code[..length], &before, utf);
        }
        for at in 0..code.len() {
            for change in [0x01, 0x80, 0xff] {
                let mut changed = code.clone();
                changed[at] ^= change;
                print(&changed, &before, utf);
                print(&changed, &[], !utf);
            }
        }
    }
    print(&[0xff; 64], &[], true);
    print(&[], &[], false);
}
