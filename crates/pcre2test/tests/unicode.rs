//! Keeps the Unicode tables of the library in step with the sources of the
//! original, which were generated from the same data files.

use std::collections::BTreeMap;
use std::path::Path;

use pcre2_oxide::raw::internal as port;

fn read(path: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = std::fs::read(root.join(path))
        .unwrap_or_else(|_| panic!("{path} is missing, clone the original"));
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Removes the C comments.
fn without_comments(source: &str) -> String {
    let mut text = String::new();
    let mut rest = source;
    while let Some(start) = rest.find("/*") {
        text.push_str(&rest[..start]);
        let end = rest[start..].find("*/").expect("a closed comment");
        rest = &rest[start + end + 2..];
    }
    text.push_str(rest);
    // clang-format also left `//` comments in the original.
    text.lines()
        .map(|line| line.split("//").next().unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text between a marker and the next end marker, from the last place
/// where the marker stands. The first place can be a dummy table for a
/// build without Unicode.
fn body<'a>(source: &'a str, marker: &str, end: &str) -> &'a str {
    let start = source
        .rfind(marker)
        .unwrap_or_else(|| panic!("no {marker}"))
        + marker.len();
    let length = source[start..]
        .find(end)
        .unwrap_or_else(|| panic!("no {end} after {marker}"));
    &source[start..start + length]
}

/// The numbers of a C table.
fn numbers(source: &str, name: &str) -> Vec<i64> {
    let text = without_comments(body(source, &format!("PRIV({name})[] ="), "};"));
    text.split(|c: char| c == ',' || c == '{' || c == '}' || c.is_whitespace())
        .filter(|token| !token.is_empty())
        .map(|token| {
            let token = token.trim_end_matches('u');
            if token == "NOTACHAR" {
                0xffff_ffff
            } else if let Some(hex) = token.strip_prefix("0x") {
                i64::from_str_radix(hex, 16).expect("a hexadecimal number")
            } else {
                token
                    .parse()
                    .unwrap_or_else(|_| panic!("{token} in {name} is no number"))
            }
        })
        .collect()
}

/// A number that the original assigns to a name.
fn scalar(source: &str, name: &str) -> i64 {
    body(source, &format!("PRIV({name}) = "), ";")
        .parse()
        .unwrap_or_else(|_| panic!("{name} is no number"))
}

fn wide<T: Copy + Into<i64>>(table: &[T]) -> Vec<i64> {
    table.iter().map(|&value| value.into()).collect()
}

/// The values of the property names of pcre2_ucp.h. The names of an enum
/// count from zero. The two sizes are definitions.
fn original_properties() -> BTreeMap<String, u64> {
    let header = without_comments(&read("upstream/src/pcre2_ucp.h"));
    let mut values = BTreeMap::new();
    let mut rest = header.as_str();
    while let Some(start) = rest.find("enum {") {
        let end = start + rest[start..].find('}').expect("a closed enum");
        let names = rest[start + "enum {".len()..end]
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty());
        for (value, name) in names.enumerate() {
            let known = values.insert(name.to_string(), value as u64);
            assert_eq!(known, None, "{name} is defined twice");
        }
        rest = &rest[end..];
    }
    for line in header.lines() {
        let mut words = line.split_whitespace();
        if words.next() == Some("#define") {
            if let (Some(name), Some(value)) = (words.next(), words.next()) {
                values.insert(name.to_string(), value.parse().expect("a size"));
            }
        }
    }
    values
}

/// The name that the port gives to a name of pcre2_ucp.h.
fn port_name(original: &str) -> String {
    let Some(name) = original.strip_prefix("ucp_") else {
        return original.to_uppercase();
    };
    let (prefix, name) = if let Some(rest) = name.strip_prefix("gb") {
        ("UCP_GB_", rest)
    } else if let Some(rest) = name.strip_prefix("bidi") {
        ("UCP_BIDI_", rest)
    } else {
        ("UCP_", name)
    };
    format!("{prefix}{}", name.to_uppercase())
}

/// The constants of a Rust file with their values.
fn port_constants(path: &str) -> BTreeMap<String, u64> {
    let mut values = BTreeMap::new();
    for line in read(path).lines() {
        let Some(definition) = line.strip_prefix("pub const ") else {
            continue;
        };
        let (name, rest) = definition.split_once(':').expect("a typed constant");
        let (_, value) = rest.split_once('=').expect("a constant with a value");
        if let Ok(value) = value.trim().trim_end_matches(';').parse() {
            values.insert(name.to_string(), value);
        }
    }
    values
}

#[test]
fn property_values_match_the_original() {
    let theirs: BTreeMap<String, u64> = original_properties()
        .into_iter()
        .map(|(name, value)| (port_name(&name), value))
        .collect();
    let ours = port_constants("crates/pcre2/src/ucd/ucp.rs");
    assert!(theirs.len() > 300, "the header was not parsed");
    assert_eq!(theirs.len(), original_properties().len());
    assert_eq!(theirs, ours);

    // The file that was read is the one that was compiled.
    assert_eq!(theirs["UCP_SCRIPT_COUNT"], port::UCP_SCRIPT_COUNT as u64);
    assert_eq!(theirs["UCP_BPROP_COUNT"], port::UCP_BPROP_COUNT as u64);
    assert_eq!(theirs["UCP_UNKNOWN"], u64::from(port::UCP_UNKNOWN));
    assert_eq!(theirs["UCP_ZS"], u64::from(port::UCP_ZS));
    assert_eq!(theirs["UCP_BIDI_WS"], u64::from(port::UCP_BIDI_WS));
    assert_eq!(
        theirs["UCP_GB_EXTENDED_PICTOGRAPHIC"],
        u64::from(port::UCP_GB_EXTENDED_PICTOGRAPHIC)
    );
    assert_eq!(theirs["UCP_XID_START"], u64::from(port::UCP_XID_START));
    assert_eq!(
        theirs["UCD_SCRIPT_SETS_ITEM_SIZE"],
        port::UCD_SCRIPT_SETS_ITEM_SIZE as u64
    );
    assert_eq!(
        theirs["UCD_BOOLPROP_SETS_ITEM_SIZE"],
        port::UCD_BOOLPROP_SETS_ITEM_SIZE as u64
    );
}

#[test]
fn character_tables_match_the_original() {
    let source = read("upstream/src/pcre2_ucd.c");

    assert_eq!(
        body(&source, "PRIV(unicode_version) = \"", "\""),
        port::UNICODE_VERSION
    );
    assert_eq!(
        numbers(&source, "ucd_caseless_sets"),
        wide(&port::UCD_CASELESS_SETS)
    );
    assert_eq!(
        scalar(&source, "ucd_turkish_dotted_i_caseset"),
        i64::from(port::UCD_TURKISH_DOTTED_I_CASESET)
    );
    assert_eq!(
        numbers(&source, "ucd_nocase_ranges"),
        wide(&port::UCD_NOCASE_RANGES)
    );
    assert_eq!(
        scalar(&source, "ucd_nocase_ranges_size"),
        i64::from(port::UCD_NOCASE_RANGES_SIZE)
    );
    assert_eq!(
        numbers(&source, "ucd_digit_sets"),
        wide(&port::UCD_DIGIT_SETS)
    );
    assert_eq!(
        numbers(&source, "ucd_script_sets"),
        wide(&port::UCD_SCRIPT_SETS)
    );
    assert_eq!(
        numbers(&source, "ucd_boolprop_sets"),
        wide(&port::UCD_BOOLPROP_SETS)
    );
    assert_eq!(numbers(&source, "ucd_stage1"), wide(&port::UCD_STAGE1));
    assert_eq!(numbers(&source, "ucd_stage2"), wide(&port::UCD_STAGE2));

    let theirs = numbers(&source, "ucd_records");
    let ours: Vec<i64> = port::UCD_RECORDS
        .iter()
        .flat_map(|record| {
            [
                i64::from(record.script),
                i64::from(record.chartype),
                i64::from(record.gbprop),
                i64::from(record.caseset),
                i64::from(record.other_case),
                i64::from(record.scriptx_bidiclass),
                i64::from(record.bprops),
            ]
        })
        .collect();
    assert!(theirs.len() > 7000, "the records were not parsed");
    assert_eq!(theirs, ours);

    let block_size: usize = body(&source, "#if UCD_BLOCK_SIZE != ", "\n")
        .parse()
        .expect("a block size");
    assert_eq!(block_size, port::UCD_BLOCK_SIZE);
}

/// The numeric definitions of pcre2_internal.h with a prefix.
fn definitions(prefix: &str) -> BTreeMap<String, u64> {
    let mut values = BTreeMap::new();
    for line in read("upstream/src/pcre2_internal.h").lines() {
        let mut words = line.split_whitespace();
        if words.next() != Some("#define") {
            continue;
        }
        if let (Some(name), Some(value)) = (words.next(), words.next()) {
            if let (true, Ok(value)) = (name.starts_with(prefix), value.parse()) {
                values.insert(name.to_string(), value);
            }
        }
    }
    values
}

#[test]
fn property_names_match_the_original() {
    let source = read("upstream/src/pcre2_ucptables_inc.h");
    let properties = original_properties();
    let types = definitions("PT_");

    // The names stand in the identifiers of the strings that make the long
    // string of names.
    let mut names = Vec::new();
    for line in body(&source, "PRIV(utt_names)[] =", ";").lines() {
        let Some(name) = line.trim().strip_prefix("STRING_") else {
            continue;
        };
        let name = name.strip_suffix('0').expect("a name with a zero");
        names.extend_from_slice(name.replace("_AMPERSAND", "&").as_bytes());
        names.push(0);
    }
    assert_eq!(names, port::UTT_NAMES);

    let theirs: Vec<(u64, u64, u64)> = body(&source, "PRIV(utt)[] = {", "};")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let fields: Vec<&str> = line
                .split(|c: char| "{},".contains(c) || c.is_whitespace())
                .filter(|field| !field.is_empty())
                .collect();
            let [offset, ptype, value] = fields[..] else {
                panic!("{line} is no entry");
            };
            let value = match value {
                "0" => 0,
                name => properties[name],
            };
            (offset.parse().expect("an offset"), types[ptype], value)
        })
        .collect();
    let ours: Vec<(u64, u64, u64)> = port::UTT
        .iter()
        .map(|entry| {
            (
                u64::from(entry.name_offset),
                u64::from(entry.ptype),
                u64::from(entry.value),
            )
        })
        .collect();
    assert!(theirs.len() > 500, "the table was not parsed");
    assert_eq!(theirs, ours);
}

#[test]
fn category_and_grapheme_tables_match_the_original() {
    let source = without_comments(&read("upstream/src/pcre2_tables.c"));
    let properties = original_properties();

    let general: Vec<u64> = body(&source, "PRIV(ucp_gentype)[] = {", "};")
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| properties[name])
        .collect();
    assert_eq!(
        general,
        port::UCP_GENTYPE.map(u64::from),
        "the general categories"
    );

    // An entry of the grapheme table is a union of single bits. The macro
    // ESZ stands for three of them.
    let esz = body(&source, "#define ESZ ", "\n");
    let rules: Vec<u64> = body(&source, "PRIV(ucp_gbtable)[] = {", "};")
        .split(',')
        .filter(|entry| !entry.trim().is_empty())
        .map(|entry| {
            entry
                .replace("ESZ", esz)
                .split('|')
                .map(|term| {
                    let term = term.trim().trim_matches(['(', ')']);
                    match term.split_once("<<") {
                        Some((one, name)) => {
                            let (one, name) = (one.trim(), name.trim());
                            assert!(one == "1" || one == "1u", "{term}");
                            1 << properties[name]
                        }
                        None => {
                            assert_eq!(term, "0");
                            0
                        }
                    }
                })
                .fold(0, |bits, bit| bits | bit)
        })
        .collect();
    assert_eq!(
        rules,
        port::UCP_GBTABLE.map(u64::from),
        "the grapheme rules"
    );
}

#[test]
fn layout_of_a_record_matches_the_original() {
    let ucd = definitions("UCD_");
    assert_eq!(ucd["UCD_BLOCK_SIZE"], port::UCD_BLOCK_SIZE as u64);
    assert_eq!(
        ucd["UCD_BIDICLASS_SHIFT"],
        u64::from(port::UCD_BIDICLASS_SHIFT)
    );

    // The script extension of a record of the original is read with its
    // mask, and the bidi class with its shift.
    let source = read("upstream/src/pcre2_ucd.c");
    let records = numbers(&source, "ucd_records");
    for (theirs, ours) in records.chunks(7).zip(&port::UCD_RECORDS) {
        assert_eq!(theirs[5] & 0x3ff, ours.scriptx() as i64);
        assert_eq!(theirs[5] >> 11, i64::from(ours.bidiclass()));
        assert_eq!(theirs[6] & 0xfff, ours.bprops() as i64);
    }
}

#[test]
fn utf8_tables_match_the_original() {
    let source = read("upstream/src/pcre2_tables.c");
    assert_eq!(numbers(&source, "utf8_table1"), wide(&port::UTF8_TABLE1));
    assert_eq!(numbers(&source, "utf8_table2"), wide(&port::UTF8_TABLE2));
    assert_eq!(numbers(&source, "utf8_table3"), wide(&port::UTF8_TABLE3));
    // The original pads the table for first bytes that are not valid, and
    // no reader uses the padding.
    let theirs = numbers(&source, "utf8_table4");
    let (valid, padding) = theirs.split_at(port::UTF8_TABLE4.len());
    assert_eq!(valid, wide(&port::UTF8_TABLE4));
    assert_eq!(padding, [0; 8]);
}
