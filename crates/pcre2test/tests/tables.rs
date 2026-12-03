//! Keeps the modifier table and the control bits of the driver in step with
//! pcre2test.c of the original. Both sources are compared as text, which
//! works because the driver names its constants like the original.

use std::collections::BTreeMap;
use std::path::Path;

fn sources() -> (String, String) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let original = std::fs::read(root.join("upstream/src/pcre2test.c"))
        .expect("upstream/src/pcre2test.c is missing, clone the original");
    let port = std::fs::read_to_string(root.join("crates/pcre2test/src/modifiers.rs")).unwrap();
    (String::from_utf8_lossy(&original).into_owned(), port)
}

/// The five fields of a table row, without white space.
fn fields(row: &str) -> Vec<String> {
    row.split(',')
        .map(|field| field.split_whitespace().collect())
        .collect()
}

/// The rows of `modlist[]` in pcre2test.c.
fn original_rows(source: &str) -> Vec<Vec<String>> {
    source
        .lines()
        .skip_while(|line| !line.starts_with("static modstruct modlist[]"))
        .skip(1)
        .take_while(|line| !line.starts_with("};"))
        .filter_map(|line| {
            let row = line.trim().strip_prefix('{')?;
            let row = &row[..row.rfind('}')?];
            // A comment can stand inside the braces of a row.
            let row = match (row.find("/*"), row.find("*/")) {
                (Some(start), Some(end)) => format!("{}{}", &row[..start], &row[end + 2..]),
                _ => row.to_string(),
            };
            Some(fields(&row))
        })
        .filter(|row| !PENDING.contains(&row[0].as_str()))
        .collect()
}

/// The modifiers and control bits of the next version of the original that
/// the port does not have yet.
const PENDING: &[&str] = &["\"null_substitute_buffer\"", "CTL2_NULL_SUBSTITUTE_BUFFER"];

/// The rows of `MODLIST` in modifiers.rs.
fn port_rows(source: &str) -> Vec<Vec<String>> {
    source
        .lines()
        .filter_map(|line| {
            let row = line.trim().strip_prefix("m(")?;
            Some(fields(row.strip_suffix("),")?))
        })
        .collect()
}

/// Turns a field name of the original, such as `PO(tables_id)`, into the
/// name of the variant that the port uses for it, `TablesId`.
fn field_variant(offset: &str, kind: &str) -> String {
    let Some(name) = offset.split(['(', ')']).nth(1) else {
        // A modifier without a field of its own sets the context by a call.
        return match kind {
            "MOD_OPTMZ" => "Optimize".to_string(),
            "MOD_NL" => "Newline".to_string(),
            _ => format!("no field for {offset}"),
        };
    };
    name.split('_')
        .map(|word| {
            let mut letters = word.chars();
            let first = letters.next().map(|c| c.to_ascii_uppercase());
            first.into_iter().chain(letters).collect::<String>()
        })
        .collect()
}

#[test]
fn modifier_table_matches_the_original() {
    let (original, port) = sources();
    let original = original_rows(&original);
    let port = port_rows(&port);
    assert!(original.len() > 150, "modlist[] was not parsed");
    assert_eq!(original.len(), port.len());

    for (theirs, ours) in original.iter().zip(&port) {
        assert_eq!(theirs.len(), 5, "{theirs:?}");
        assert_eq!(ours.len(), 5, "{ours:?}");
        let name = &theirs[0];
        assert_eq!(name, &ours[0]);
        let which = format!(
            "MOD_{}",
            ours[1].trim_start_matches("Which::").to_uppercase()
        );
        assert_eq!(theirs[1], which, "applicability of {name}");
        let kind = format!(
            "MOD_{}",
            ours[2].trim_start_matches("Kind::").to_uppercase()
        );
        assert_eq!(theirs[2], kind, "type of {name}");
        // The value of a number-or-name modifier is the offset of its
        // numbers in the original. The port finds them by the field.
        if kind != "MOD_NN" {
            assert_eq!(theirs[3], ours[3], "value of {name}");
        }
        let field = format!("Field::{}", field_variant(&theirs[4], &kind));
        assert_eq!(field, ours[4], "field of {name}");
    }
}

/// The plain control bits defined in a source, by name.
fn control_bits(source: &str, prefix: &str, end_of_name: char) -> BTreeMap<String, u32> {
    source
        .lines()
        .filter_map(|line| {
            let definition = line.strip_prefix(prefix)?;
            if !definition.starts_with("CTL") {
                return None;
            }
            let (name, rest) = definition.split_once(end_of_name)?;
            if PENDING.contains(&name) {
                return None;
            }
            let hex = rest.split("0x").nth(1)?;
            let digits: String = hex
                .chars()
                .filter(|&c| c != '_')
                .take_while(char::is_ascii_hexdigit)
                .collect();
            Some((name.to_string(), u32::from_str_radix(&digits, 16).ok()?))
        })
        .collect()
}

#[test]
fn control_bits_match_the_original() {
    let (original, port) = sources();
    let original = control_bits(&original, "#define ", ' ');
    let port = control_bits(&port, "pub(crate) const ", ':');
    assert!(original.len() > 50, "the control bits were not parsed");
    assert_eq!(original, port);
}
