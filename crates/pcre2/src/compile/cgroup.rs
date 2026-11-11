//! The groups with names. After pcre2_compile_cgroup.c and the definitions
//! in pcre2_compile.h and pcre2_intmodedep.h.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_made_of_the_first_and_the_last_code_unit() {
        assert_eq!(get_hash_from_name(b"n"), 0x376e);
        assert_eq!(get_hash_from_name(b"abc"), 0x61 | (0x63 << 7));
        assert_eq!(get_hash_from_name(b"a_c"), get_hash_from_name(b"abc"));
        // The top bit stays free for the mark of a duplicate.
        assert_eq!(get_hash_from_name(b"\xff\xff"), NAMED_GROUP_HASH_MASK);
    }
}
