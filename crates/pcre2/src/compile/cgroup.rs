//! The groups with names and the lists of groups after a call. After
//! pcre2_compile_cgroup.c and the definitions in pcre2_compile.h and
//! pcre2_intmodedep.h.

use super::errors::{ERR15, ERR53};
use super::generate::Generator;
use super::meta::{
    meta_code, meta_data, META_CAPTURE_NAME, META_CAPTURE_NUMBER, META_OFFSET, SIZEOFFSET,
};
use super::CompileBlock;
use crate::code_unit::CodeUnit;
use crate::name_table::NameTable;

/// The groups of a list after a call, `recurse_arguments` of the original.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RecurseArguments {
    /// The numbers of the groups in ascending order, without duplicates.
    pub captures: Vec<u16>,
    /// The count of elements of the parsed pattern that the list takes.
    pub skip_size: usize,
}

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
pub(crate) fn get_hash_from_name<U: CodeUnit>(name: &[U]) -> u16 {
    let first = name.first().map_or(0, |unit| unit.to_u32());
    let last = name.last().map_or(0, |unit| unit.to_u32());
    ((first & 0x7f) | ((last & 0xff) << 7)) as u16
}

/// Finds a name in the list of groups with names. The entry is the first
/// one for the name. `_pcre2_compile_find_named_group()` of the original.
pub(crate) fn find_named_group<'g, U: CodeUnit>(
    pattern: &[U],
    groups: &'g [NamedGroup],
    name: &[U],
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

/// Finds the entries of a name with duplicates in the table of names and
/// notes their groups as back references. Returns the index of the first
/// entry and the count of entries. `_pcre2_compile_find_dupname_details()`
/// of the original.
pub(crate) fn find_dupname_details<U: CodeUnit>(
    cb: &mut CompileBlock<'_, U>,
    name_table: &[U],
    name: &[U],
) -> Option<(usize, usize)> {
    let table = NameTable::new(name_table, usize::from(cb.name_entry_size));
    let index = (0..table.len()).find(|&index| table.name(index) == name)?;
    let mut count = 0;
    for entry in index..table.len() {
        if table.name(entry) != name {
            break;
        }
        let number = table.number(entry);
        cb.backref_map |= if number < 32 { 1 << number } else { 1 };
        cb.top_backref = cb.top_backref.max(number);
        count += 1;
    }
    Some((index, count))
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
pub(crate) fn add_name_to_table<U: CodeUnit>(
    pattern: &[U],
    groups: &[NamedGroup],
    index: usize,
    table: &mut [U],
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
        let entry = &table[slot + U::IMM2_SIZE..slot + entry_size];
        let mut order = name.cmp(&entry[..length]);
        if order.is_eq() && entry[length] != U::default() {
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
        if U::IMM2_SIZE == 2 {
            entry[0] = U::from_u32(number >> 8);
            entry[1] = U::from_u32(number & 0xff);
        } else {
            entry[0] = U::from_u32(number);
        }
        entry[U::IMM2_SIZE..U::IMM2_SIZE + length].copy_from_slice(name);
        entry[U::IMM2_SIZE + length..].fill(U::default());
        slot += entry_size;
    }
    tablecount + duplicates + 1
}

impl<U: CodeUnit> Generator<'_, '_, U> {
    /// Checks the list of groups after a call or in a scan of a substring,
    /// which starts after the element at `pptr`, and counts its groups. A
    /// name of one group becomes its number in the parsed pattern, a name
    /// with duplicates becomes the index of its first group in the list of
    /// names. `offset` is the offset of the item in the pattern, from which
    /// the elements of the list count theirs.
    /// `_pcre2_compile_process_capture_list()` of the original.
    pub(super) fn process_capture_list(
        &mut self,
        mut pptr: usize,
        mut offset: usize,
    ) -> Result<usize, i32> {
        let mut size = 0;
        loop {
            pptr += 1;
            let item = self.at(pptr);
            match meta_code(item) {
                META_OFFSET => {
                    offset = self.offset_after(pptr);
                    pptr += SIZEOFFSET;
                }
                META_CAPTURE_NAME => {
                    offset = offset.wrapping_add(meta_data(item) as usize);
                    pptr += 1;
                    let length = self.at(pptr) as usize;
                    let pattern = self.cb.upattern;
                    let groups = &self.cb.named_groups;
                    let index = pattern
                        .get(offset..offset.saturating_add(length))
                        .and_then(|name| find_named_group(pattern, groups, name))
                        .and_then(|found| groups.iter().position(|ng| std::ptr::eq(ng, found)));
                    let Some(index) = index else {
                        self.cb.erroroffset = offset;
                        return Err(ERR15);
                    };
                    let ng = groups[index];
                    if ng.hash_dup & NAMED_GROUP_IS_DUPNAME == 0 {
                        self.set_parsed(pptr - 1, META_CAPTURE_NUMBER);
                        self.set_parsed(pptr, ng.number);
                        size += 1;
                        continue;
                    }
                    // The later entries of a name have the offset of the
                    // first one.
                    let duplicates = groups[index + 1..]
                        .iter()
                        .filter(|later| later.name == ng.name)
                        .count();
                    self.set_parsed(pptr - 1, META_CAPTURE_NAME);
                    self.set_parsed(pptr, index as u32);
                    size += 1 + duplicates;
                }
                META_CAPTURE_NUMBER => {
                    offset = offset.wrapping_add(meta_data(item) as usize);
                    pptr += 1;
                    let number = self.at(pptr);
                    if number > self.cb.bracount {
                        self.cb.erroroffset = offset;
                        return Err(ERR15);
                    }
                    self.cb.top_backref = self.cb.top_backref.max(number);
                    size += 1;
                }
                _ => return Ok(size),
            }
        }
    }

    /// Checks the list of groups at the start of a scan of a substring in
    /// the first run, which starts at `pptr`, and counts the length of its
    /// code. A group that is in the list already gets the number zero, so
    /// that the second run leaves it out, and so does a name with
    /// duplicates whose groups are all in the list already. Returns the
    /// index of the last element of the list.
    /// `_pcre2_compile_parse_scan_substr_args()` of the original.
    pub(super) fn parse_scan_substr_args(
        &mut self,
        mut pptr: usize,
        lengthptr: &mut usize,
    ) -> Result<usize, i32> {
        self.process_capture_list(pptr - 1, 0)?;
        // The highest group in the list can be the highest group.
        let mut captures = vec![false; self.cb.bracount as usize + 1];
        loop {
            match meta_code(self.at(pptr)) {
                META_OFFSET => pptr += 1 + SIZEOFFSET,
                META_CAPTURE_NAME => {
                    let index = self.at(pptr + 1) as usize;
                    pptr += 2;
                    let groups = &self.cb.named_groups;
                    let ng = *groups.get(index).ok_or(ERR53)?;
                    let mut all_found = true;
                    for group in groups[index..].iter().filter(|later| later.name == ng.name) {
                        let found = captures.get_mut(group.number as usize).ok_or(ERR53)?;
                        if !*found {
                            *found = true;
                            all_found = false;
                        }
                    }
                    if !all_found {
                        *lengthptr += 1 + 2 * U::IMM2_SIZE;
                        continue;
                    }
                    self.set_parsed(pptr - 2, META_CAPTURE_NUMBER);
                    self.set_parsed(pptr - 1, 0);
                }
                META_CAPTURE_NUMBER => {
                    let number = self.at(pptr + 1) as usize;
                    pptr += 2;
                    let found = captures.get_mut(number).ok_or(ERR53)?;
                    if *found {
                        self.set_parsed(pptr - 1, 0);
                        continue;
                    }
                    *found = true;
                    *lengthptr += 1 + U::IMM2_SIZE;
                }
                _ => break,
            }
        }
        Ok(pptr - 1)
    }

    /// Works out the groups of the list after a call, which follows the
    /// element at `pptr_start`. `_pcre2_compile_parse_recurse_args()` of the
    /// original, which sorts them by a heap sort of its own.
    pub(super) fn parse_recurse_args(
        &mut self,
        pptr_start: usize,
        offset: usize,
    ) -> Result<RecurseArguments, i32> {
        let size = self.process_capture_list(pptr_start, offset)?;
        let mut captures = Vec::with_capacity(size);
        let mut pptr = pptr_start;
        loop {
            pptr += 1;
            match meta_code(self.at(pptr)) {
                META_OFFSET => pptr += SIZEOFFSET,
                META_CAPTURE_NAME => {
                    pptr += 1;
                    let groups = &self.cb.named_groups;
                    let index = self.at(pptr) as usize;
                    let ng = *groups.get(index).ok_or(ERR53)?;
                    let numbers = std::iter::once(&ng)
                        .chain(
                            groups[index + 1..]
                                .iter()
                                .filter(|later| later.name == ng.name),
                        )
                        .map(|group| group.number as u16);
                    captures.extend(numbers);
                }
                META_CAPTURE_NUMBER => {
                    pptr += 1;
                    captures.push(self.at(pptr) as u16);
                }
                _ => break,
            }
        }
        captures.sort_unstable();
        captures.dedup();
        Ok(RecurseArguments {
            captures,
            skip_size: pptr - pptr_start - 1,
        })
    }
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
