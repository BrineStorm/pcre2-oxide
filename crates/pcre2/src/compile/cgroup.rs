//! The groups with names. After pcre2_compile_cgroup.c and the definitions
//! in pcre2_compile.h and pcre2_intmodedep.h.

use crate::internal::IMM2_SIZE;

/// The part of `NamedGroup::hash_dup` with the hash of the name.
pub(crate) const NAMED_GROUP_HASH_MASK: u16 = 0x7fff;
/// The bit of `NamedGroup::hash_dup` for a name that more than one group
/// has.
pub(crate) const NAMED_GROUP_IS_DUPNAME: u16 = 0x8000;

/// A group with a name, `named_group` of the original.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NamedGroup {
    /// The offset of the name in the pattern. A later entry for a name that
    /// is there already has the offset of the first entry.
    pub name: usize,
    /// The number of the group.
    pub number: u32,
    /// The length of the name. It is zero in a later entry for a name that
    /// is there already.
    pub length: u16,
    /// The hash of the name, and the bit for a name with duplicates.
    pub hash_dup: u16,
}

/// The hash of a name, which must not be empty. It is made of the first and
/// the last code unit and has 15 bits. `_pcre2_compile_get_hash_from_name()`
/// of the original.
pub(crate) fn get_hash_from_name(name: &[u8]) -> u16 {
    let first = name.first().copied().unwrap_or(0);
    let last = name.last().copied().unwrap_or(0);
    u16::from(first & 0x7f) | (u16::from(last) << 7)
}

/// Finds a name in the list of groups with names. The entry is the first
/// one for the name. `_pcre2_compile_find_named_group()` of the original.
pub(crate) fn find_named_group<'g>(
    pattern: &[u8],
    groups: &'g [NamedGroup],
    name: &[u8],
) -> Option<&'g NamedGroup> {
    if name.is_empty() {
        return None;
    }
    let hash = get_hash_from_name(name);
    groups.iter().find(|group| {
        usize::from(group.length) == name.len()
            && group.hash_dup & NAMED_GROUP_HASH_MASK == hash
            && pattern.get(group.name..group.name + name.len()) == Some(name)
    })
}

/// Finds the entries of a name with duplicates in the table of names.
/// Returns the index of the first one and their count, together with the
/// numbers of their groups. `_pcre2_compile_find_dupname_details()` of the
/// original, which notes the numbers as back references itself.
pub(crate) fn find_dupname_details(
    name: &[u8],
    table: &[u8],
    entry_size: usize,
) -> Option<(usize, Vec<u32>)> {
    let is_name = |entry: &[u8]| {
        entry.get(IMM2_SIZE..IMM2_SIZE + name.len()) == Some(name)
            && entry.get(IMM2_SIZE + name.len()) == Some(&0)
    };
    let mut entries = table.chunks(entry_size.max(1)).enumerate();
    let (index, first) = entries.find(|(_, entry)| is_name(entry))?;
    let number = |entry: &[u8]| (u32::from(entry[0]) << 8) | u32::from(entry[1]);
    let mut numbers = vec![number(first)];
    numbers.extend(
        entries
            .map(|(_, entry)| entry)
            .take_while(|entry| is_name(entry))
            .map(number),
    );
    Some((index, numbers))
}

/// Adds a name to the table of names, which is kept in the order of the
/// names. `_pcre2_compile_add_name_to_table()` of the original.
///
/// `index` is the first entry of the name in the list of groups. The later
/// entries of a name with duplicates are added with it, so that they stand
/// in the order of the pattern. An entry of the table has the number of
/// the group in two code units and the name with zeros up to its size.
/// `tablecount` is the count of entries in the table so far. Returns the
/// new count.
pub(crate) fn add_name_to_table(
    pattern: &[u8],
    groups: &[NamedGroup],
    index: usize,
    table: &mut [u8],
    entry_size: usize,
    tablecount: usize,
) -> usize {
    let first = groups[index];
    let length = usize::from(first.length);
    let name = &pattern[first.name..first.name + length];
    let later = &groups[index + 1..];
    let duplicates = if first.hash_dup & NAMED_GROUP_IS_DUPNAME != 0 {
        later
            .iter()
            .filter(|group| group.name == first.name)
            .count()
    } else {
        0
    };

    // Find the place of the name and make room there. A name that is the
    // start of a longer one stands before it.
    let mut slot = 0;
    for i in 0..tablecount {
        let entry = &table[slot + IMM2_SIZE..slot + entry_size];
        let mut order = name.cmp(&entry[..length]);
        if order.is_eq() && entry[length] != 0 {
            order = std::cmp::Ordering::Less;
        }
        if order.is_lt() {
            let moved = (tablecount - i) * entry_size;
            table.copy_within(slot..slot + moved, slot + entry_size * (duplicates + 1));
            break;
        }
        slot += entry_size;
    }

    let numbers = std::iter::once(first.number).chain(
        later
            .iter()
            .filter(|group| group.name == first.name)
            .take(duplicates)
            .map(|group| group.number),
    );
    for number in numbers {
        let entry = &mut table[slot..slot + entry_size];
        entry[0] = (number >> 8) as u8;
        entry[1] = number as u8;
        entry[IMM2_SIZE..IMM2_SIZE + length].copy_from_slice(name);
        entry[IMM2_SIZE + length..].fill(0);
        slot += entry_size;
    }
    tablecount + duplicates + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table of names of a pattern, as the numbers and names of its
    /// entries.
    fn table(pattern: &[u8], options: u32) -> Vec<(u32, String)> {
        use super::super::parse::parse_regex;
        use super::super::test_support::{block, LF};

        let mut cb = block(pattern, LF);
        parse_regex(0, options, 0, &mut cb).unwrap();
        let entry_size = usize::from(cb.name_entry_size);
        let mut table = vec![0xff; cb.named_groups.len() * entry_size];
        let mut count = 0;
        for index in 0..cb.named_groups.len() {
            if cb.named_groups[index].length > 0 {
                count = add_name_to_table(
                    pattern,
                    &cb.named_groups,
                    index,
                    &mut table,
                    entry_size,
                    count,
                );
            }
        }
        assert_eq!(count, cb.named_groups.len());
        table
            .chunks(entry_size)
            .map(|entry| {
                let number = (u32::from(entry[0]) << 8) | u32::from(entry[1]);
                let name: Vec<u8> = entry[2..].iter().copied().take_while(|&c| c != 0).collect();
                // The rest of an entry is filled with zeros.
                assert!(entry[2 + name.len()..].iter().all(|&c| c == 0));
                (number, String::from_utf8(name).unwrap())
            })
            .collect()
    }

    fn entries(list: &[(u32, &str)]) -> Vec<(u32, String)> {
        list.iter()
            .map(|&(number, name)| (number, name.to_string()))
            .collect()
    }

    #[test]
    fn table_of_names_is_in_the_order_of_the_names() {
        assert_eq!(
            table(b"(?<b>)(?<a>)(?<ab>)(?<B>)", 0),
            entries(&[(4, "B"), (2, "a"), (3, "ab"), (1, "b")])
        );
        // A name stands before a longer one that starts with it.
        assert_eq!(
            table(b"(?<abc>)(?<ab>)(?<a>)", 0),
            entries(&[(3, "a"), (2, "ab"), (1, "abc")])
        );
        assert_eq!(table(b"(?<long_name>)(x)", 0), entries(&[(1, "long_name")]));
    }

    #[test]
    fn duplicates_of_a_name_stand_together_in_the_order_of_the_pattern() {
        use crate::consts::PCRE2_DUPNAMES;
        assert_eq!(
            table(b"(?<n>)(?<m>)(?<n>)(?<a>)(?<n>)", PCRE2_DUPNAMES),
            entries(&[(4, "a"), (2, "m"), (1, "n"), (3, "n"), (5, "n")])
        );
        // The same name for the same number is one entry.
        assert_eq!(
            table(b"(?|(?<n>a)|(?<n>b))(?<m>)", 0),
            entries(&[(2, "m"), (1, "n")])
        );
    }

    #[test]
    fn hash_is_made_of_the_first_and_the_last_code_unit() {
        assert_eq!(get_hash_from_name(b"n"), 0x376e);
        assert_eq!(get_hash_from_name(b"abc"), 0x61 | (0x63 << 7));
        assert_eq!(get_hash_from_name(b"a_c"), get_hash_from_name(b"abc"));
        // The top bit stays free for the mark of a duplicate.
        assert_eq!(get_hash_from_name(b"\xff\xff"), NAMED_GROUP_HASH_MASK);
    }
}
