//! The table of the names of groups in a compiled pattern, with the layout
//! that pcre2_internal.h describes. An entry has the number of its group in
//! `IMM2_SIZE` code units and then the name, ended and padded by zeros to
//! the size of the entry for the longest name. The entries are sorted by
//! name, and those of a name with duplicates follow each other in the order
//! of the groups.

use crate::compile::RealCode;
use crate::internal::IMM2_SIZE;

/// A view of the entries of a table of names.
#[derive(Debug, Clone, Copy)]
pub struct NameTable<'a> {
    table: &'a [u8],
    entry_size: usize,
}

impl<'a> NameTable<'a> {
    /// The entries in a table with entries of a size.
    pub fn new(table: &'a [u8], entry_size: usize) -> Self {
        NameTable { table, entry_size }
    }

    /// The names of a compiled pattern, without the lists of characters of
    /// classes that the code block keeps after them.
    pub fn of(re: &'a RealCode) -> Self {
        let entry_size = usize::from(re.name_entry_size);
        let length = (usize::from(re.name_count) * entry_size).min(re.name_table.len());
        Self::new(&re.name_table[..length], entry_size)
    }

    /// The number of entries.
    pub fn len(&self) -> usize {
        if self.entry_size == 0 {
            0
        } else {
            self.table.len().div_ceil(self.entry_size)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn entry(&self, index: usize) -> &'a [u8] {
        let start = index.saturating_mul(self.entry_size);
        let end = start.saturating_add(self.entry_size).min(self.table.len());
        self.table.get(start..end).unwrap_or_default()
    }

    /// The group number of an entry, or 0 for an entry that the table lacks.
    pub fn number(&self, index: usize) -> u32 {
        match self.entry(index) {
            [high, low, ..] => u32::from(*high) << 8 | u32::from(*low),
            _ => 0,
        }
    }

    /// The name of an entry, without the zeros after it.
    pub fn name(&self, index: usize) -> &'a [u8] {
        let name = self.entry(index).get(IMM2_SIZE..).unwrap_or_default();
        &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())]
    }

    /// The group numbers of `count` entries from `first` on, as far as the
    /// table has them. A reference to a name with duplicates gives its first
    /// entry and their count.
    pub fn numbers(&self, first: usize, count: usize) -> impl Iterator<Item = u32> + 'a {
        let table = *self;
        (first..first.saturating_add(count).min(table.len())).map(move |index| table.number(index))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_have_a_number_and_a_name() {
        let table = NameTable::new(b"\x00\x02ab\0\0\x01\x05abc\0", 6);
        assert_eq!(table.len(), 2);
        assert_eq!((table.number(0), table.name(0)), (2, &b"ab"[..]));
        assert_eq!((table.number(1), table.name(1)), (261, &b"abc"[..]));
        assert_eq!((table.number(2), table.name(2)), (0, &b""[..]));
        assert_eq!(table.numbers(1, 5).collect::<Vec<_>>(), [261]);
        assert!(NameTable::new(b"", 0).is_empty());
    }
}
