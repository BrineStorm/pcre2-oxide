//! The codes of a parsed pattern. After pcre2_compile.h.
//!
//! A parsed pattern is a vector of 32-bit values. A value less than
//! `META_END` is a literal character. For the others the top 16 bits tell
//! the item and the low 16 bits are free for data that some items need.

// The list is the full one of the original. The codes without a user wait
// for the constructs that the parser and the code generator lack so far.
#![allow(dead_code)]

pub(crate) const META_END: u32 = 0x8000_0000; // End of pattern

pub(crate) const META_ALT: u32 = 0x8001_0000; // alternation
pub(crate) const META_ATOMIC: u32 = 0x8002_0000; // atomic group
pub(crate) const META_BACKREF: u32 = 0x8003_0000; // Back ref
pub(crate) const META_BACKREF_BYNAME: u32 = 0x8004_0000; // \k'name'
pub(crate) const META_BIGVALUE: u32 = 0x8005_0000; // Next is a literal > META_END
pub(crate) const META_CALLOUT_NUMBER: u32 = 0x8006_0000; // (?C with numerical argument
pub(crate) const META_CALLOUT_STRING: u32 = 0x8007_0000; // (?C with string argument
pub(crate) const META_CAPTURE: u32 = 0x8008_0000; // Capturing parenthesis
pub(crate) const META_CIRCUMFLEX: u32 = 0x8009_0000; // ^ metacharacter
pub(crate) const META_CLASS: u32 = 0x800a_0000; // start non-empty class
pub(crate) const META_CLASS_EMPTY: u32 = 0x800b_0000; // empty class
pub(crate) const META_CLASS_EMPTY_NOT: u32 = 0x800c_0000; // negative empty class
pub(crate) const META_CLASS_END: u32 = 0x800d_0000; // end of non-empty class
pub(crate) const META_CLASS_NOT: u32 = 0x800e_0000; // start non-empty negative class
pub(crate) const META_COND_ASSERT: u32 = 0x800f_0000; // (?(?assertion)...
pub(crate) const META_COND_DEFINE: u32 = 0x8010_0000; // (?(DEFINE)...
pub(crate) const META_COND_NAME: u32 = 0x8011_0000; // (?(<name>)...
pub(crate) const META_COND_NUMBER: u32 = 0x8012_0000; // (?(digits)...
pub(crate) const META_COND_RNAME: u32 = 0x8013_0000; // (?(R&name)...
pub(crate) const META_COND_RNUMBER: u32 = 0x8014_0000; // (?(Rdigits)...
pub(crate) const META_COND_VERSION: u32 = 0x8015_0000; // (?(VERSION<op>x.y)...
pub(crate) const META_OFFSET: u32 = 0x8016_0000; // Setting offset for various META codes (e.g. META_CAPTURE_NAME)
pub(crate) const META_SCS: u32 = 0x8017_0000; // (*scan_substring:...
pub(crate) const META_CAPTURE_NAME: u32 = 0x8018_0000; // Next <name> in capture lists
pub(crate) const META_CAPTURE_NUMBER: u32 = 0x8019_0000; // Next digits in capture lists
pub(crate) const META_DOLLAR: u32 = 0x801a_0000; // $ metacharacter
pub(crate) const META_DOT: u32 = 0x801b_0000; // . metacharacter
pub(crate) const META_ESCAPE: u32 = 0x801c_0000; // \d and friends
pub(crate) const META_KET: u32 = 0x801d_0000; // closing parenthesis
pub(crate) const META_NOCAPTURE: u32 = 0x801e_0000; // no capture parens
pub(crate) const META_OPTIONS: u32 = 0x801f_0000; // (?i) and friends
pub(crate) const META_POSIX: u32 = 0x8020_0000; // POSIX class item
pub(crate) const META_POSIX_NEG: u32 = 0x8021_0000; // negative POSIX class item
pub(crate) const META_RANGE_ESCAPED: u32 = 0x8022_0000; // range with at least one escape
pub(crate) const META_RANGE_LITERAL: u32 = 0x8023_0000; // range defined literally
pub(crate) const META_RECURSE: u32 = 0x8024_0000; // Recursion
pub(crate) const META_RECURSE_BYNAME: u32 = 0x8025_0000; // (?&name)
pub(crate) const META_SCRIPT_RUN: u32 = 0x8026_0000; // (*script_run:...)

// These must be kept together to make it easy to check that an assertion is
// present where expected in a conditional group.

pub(crate) const META_LOOKAHEAD: u32 = 0x8027_0000; // (?=
pub(crate) const META_LOOKAHEADNOT: u32 = 0x8028_0000; // (?!
pub(crate) const META_LOOKBEHIND: u32 = 0x8029_0000; // (?<=
pub(crate) const META_LOOKBEHINDNOT: u32 = 0x802a_0000; // (?<!

// These cannot be conditions

pub(crate) const META_LOOKAHEAD_NA: u32 = 0x802b_0000; // (*napla:
pub(crate) const META_LOOKBEHIND_NA: u32 = 0x802c_0000; // (*naplb:

// These must be kept in this order, with consecutive values, and the _ARG
// versions of COMMIT, PRUNE, SKIP, and THEN immediately after their non-
// argument versions.

pub(crate) const META_MARK: u32 = 0x802d_0000; // (*MARK)
pub(crate) const META_ACCEPT: u32 = 0x802e_0000; // (*ACCEPT)
pub(crate) const META_FAIL: u32 = 0x802f_0000; // (*FAIL)
pub(crate) const META_COMMIT: u32 = 0x8030_0000; // These
pub(crate) const META_COMMIT_ARG: u32 = 0x8031_0000; // pairs
pub(crate) const META_PRUNE: u32 = 0x8032_0000; // must
pub(crate) const META_PRUNE_ARG: u32 = 0x8033_0000; // be
pub(crate) const META_SKIP: u32 = 0x8034_0000; // kept
pub(crate) const META_SKIP_ARG: u32 = 0x8035_0000; // in
pub(crate) const META_THEN: u32 = 0x8036_0000; // this
pub(crate) const META_THEN_ARG: u32 = 0x8037_0000; // order

// These must be kept in groups of adjacent 3 values, and all together.

pub(crate) const META_ASTERISK: u32 = 0x8038_0000; // *
pub(crate) const META_ASTERISK_PLUS: u32 = 0x8039_0000; // *+
pub(crate) const META_ASTERISK_QUERY: u32 = 0x803a_0000; // *?
pub(crate) const META_PLUS: u32 = 0x803b_0000; // +
pub(crate) const META_PLUS_PLUS: u32 = 0x803c_0000; // ++
pub(crate) const META_PLUS_QUERY: u32 = 0x803d_0000; // +?
pub(crate) const META_QUERY: u32 = 0x803e_0000; // ?
pub(crate) const META_QUERY_PLUS: u32 = 0x803f_0000; // ?+
pub(crate) const META_QUERY_QUERY: u32 = 0x8040_0000; // ??
pub(crate) const META_MINMAX: u32 = 0x8041_0000; // {n,m}  repeat
pub(crate) const META_MINMAX_PLUS: u32 = 0x8042_0000; // {n,m}+ repeat
pub(crate) const META_MINMAX_QUERY: u32 = 0x8043_0000; // {n,m}? repeat

// These meta codes must be kept in a group, with the OR/SUB/XOR in this order,
// and AND/NOT at the start/end.

pub(crate) const META_ECLASS_AND: u32 = 0x8044_0000; // && (or &) in a class
pub(crate) const META_ECLASS_OR: u32 = 0x8045_0000; // || (or |, +) in a class
pub(crate) const META_ECLASS_SUB: u32 = 0x8046_0000; // -- (or -) in a class
pub(crate) const META_ECLASS_XOR: u32 = 0x8047_0000; // ~~ (or ^) in a class
pub(crate) const META_ECLASS_NOT: u32 = 0x8048_0000; // ! in a class

// Convenience aliases.

pub(crate) const META_FIRST_QUANTIFIER: u32 = META_ASTERISK;
pub(crate) const META_LAST_QUANTIFIER: u32 = META_MINMAX_QUERY;

// This is a special "meta code" that is used only to distinguish (*asr: from
// (*sr: in the table of alphabetic assertions. It is never stored in the
// parsed pattern because (*asr: is turned into (*sr:(*atomic: at that stage.
// There is therefore no need for it to have a length entry, so use a high
// value.

pub(crate) const META_ATOMIC_SCRIPT_RUN: u32 = 0x8fff_0000;

/// The item of an element of a parsed pattern.
pub(crate) const fn meta_code(x: u32) -> u32 {
    x & 0xffff_0000
}

/// The data of an element of a parsed pattern.
pub(crate) const fn meta_data(x: u32) -> u32 {
    x & 0x0000_ffff
}

/// The number of elements that an offset into the pattern takes in a parsed
/// pattern. The high half is stored first.
pub(crate) const SIZEOFFSET: usize = 2;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use super::*;

    /// The numeric definitions of a text whose names start with `META_`.
    /// The names and values are found between `before` and `: u32 = ` or
    /// white space.
    fn definitions(source: &str, before: &str) -> BTreeMap<String, u32> {
        source
            .lines()
            .filter_map(|line| {
                let definition = line.strip_prefix(before)?;
                let name: String = definition
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                // A macro with arguments is no constant.
                if definition[name.len()..].starts_with('(') {
                    return None;
                }
                let hex = definition.split("0x").nth(1)?;
                let digits: String = hex
                    .chars()
                    .filter(|&c| c != '_')
                    .take_while(char::is_ascii_hexdigit)
                    .collect();
                Some((name, u32::from_str_radix(&digits, 16).ok()?))
            })
            .filter(|(name, _)| name.starts_with("META_"))
            .collect()
    }

    #[test]
    fn meta_codes_match_the_original() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let header = std::fs::read(root.join("upstream/src/pcre2_compile.h"))
            .expect("upstream/src/pcre2_compile.h is missing, clone the original");
        let theirs = definitions(&String::from_utf8_lossy(&header), "#define ");
        let source =
            std::fs::read_to_string(root.join("crates/pcre2/src/compile/meta.rs")).unwrap();
        let ours = definitions(&source, "pub(crate) const ");
        assert!(theirs.len() > 70, "the header was not parsed");

        assert_eq!(theirs, ours);
    }

    #[test]
    fn elements_split_into_code_and_data() {
        assert_eq!(meta_code(META_BACKREF | 12), META_BACKREF);
        assert_eq!(meta_data(META_BACKREF | 12), 12);
        assert_eq!(meta_code(0x41), 0);
        assert_eq!(META_FIRST_QUANTIFIER, META_ASTERISK);
        assert_eq!(META_LAST_QUANTIFIER, META_MINMAX_QUERY);
    }
}
