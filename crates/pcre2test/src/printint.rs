//! The listing of a compiled pattern for the `bincode` and `fullbincode`
//! modifiers, after pcre2_printint_inc.h.
//!
//! The listing is for patterns that the compiler made. A pattern with
//! damaged code gives a listing that makes no sense, but the reads stay
//! inside the code and the listing ends.

use std::fmt::Write;

use pcre2_rs::internal::*;
use pcre2_rs::{reader, CodeUnit};

/// The line that frames a listing.
pub(crate) const FRAME: &str =
    "------------------------------------------------------------------\n";

/// The number of bytes of the bitmap of a class.
const MAP_SIZE: usize = 32;

/// The parts of a compiled pattern that the listing needs.
pub struct Listing<'a, U: CodeUnit = u8> {
    pub code: &'a [U],
    /// The table of group names.
    pub name_table: &'a [U],
    /// The size of an entry of the table of names.
    pub name_entry_size: usize,
    /// The lists of characters of the classes. They end where the code
    /// starts in the original.
    pub char_lists: &'a [u8],
    pub utf: bool,
}

fn printable(c: u32) -> bool {
    (32..127).contains(&c)
}

/// The name of an opcode.
fn op_name(op: u8) -> &'static str {
    OP_NAMES.get(usize::from(op)).copied().unwrap_or("??")
}

fn op_length<U: CodeUnit>(op: u8) -> usize {
    U::OP_LENGTHS.get(usize::from(op)).copied().unwrap_or(1)
}

/// The full name of a Unicode property. The table has full names and
/// abbreviations. The full name is the longer one of two names that are
/// found, or a script name of three characters.
fn get_ucpname(ptype: u8, pvalue: u8) -> &'static str {
    let ptype = u16::from(ptype);
    let ptypex = if ptype == u16::from(PT_SC) {
        u16::from(PT_SCX)
    } else {
        ptype
    };
    let is_script =
        |entry: &UcpTypeTable| entry.ptype == u16::from(PT_SC) || entry.ptype == u16::from(PT_SCX);
    let mut found = "??";
    let mut count = 0;
    for entry in UTT.iter().rev() {
        if (entry.ptype == ptype || entry.ptype == ptypex) && entry.value == u16::from(pvalue) {
            let name = std::str::from_utf8(entry.name()).unwrap_or("??");
            if name.len() == 3 && is_script(entry) {
                return name;
            }
            if name.len() > found.len() || count == 0 {
                found = name;
            }
            count += 1;
            if count >= 2 {
                break;
            }
        }
    }
    found
}

/// A name with its first letter in upper case.
fn capitalized(name: &str) -> String {
    let mut text = name.to_string();
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}

struct Printer<'a, U: CodeUnit> {
    listing: &'a Listing<'a, U>,
    out: String,
    print_lengths: bool,
}

impl<U: CodeUnit> Printer<'_, U> {
    /// An opcode or another small value of the code, which is below 256 in
    /// every width. Past the end it is zero, which ends a listing.
    fn at(&self, pos: usize) -> u8 {
        reader::op(self.listing.code, pos)
    }

    /// A code unit of the code, for a character.
    fn unit(&self, pos: usize) -> u32 {
        reader::unit(self.listing.code, pos)
    }

    /// A number in the code, `GET` and `GET2`, which have the same size in
    /// every width of this build.
    fn get(&self, pos: usize) -> usize {
        reader::link(self.listing.code, pos)
    }

    /// Prints one character of a string. In UTF mode it can have several
    /// code units. Returns the number of additional code units used.
    fn print_char(&mut self, pos: usize) -> usize {
        let mut c = self.unit(pos);
        let one_code_unit = !self.listing.utf
            || match U::WIDTH {
                8 => c < 0x80,
                16 => c & 0xfc00 != 0xd800,
                _ => c & 0xffff_f800 != 0xd800,
            };
        if one_code_unit {
            if printable(c) {
                self.out.push(c as u8 as char);
            } else if c < 0x80 {
                let _ = write!(self.out, "\\x{c:02x}");
            } else {
                let _ = write!(self.out, "\\x{{{c:02x}}}");
            }
            return 0;
        }

        // In UTF-16 a high surrogate needs a low one after it. In UTF-32 a
        // surrogate is malformed by itself.
        if U::WIDTH != 8 {
            let low = self.unit(pos + 1);
            if U::WIDTH == 32 || low & 0xfc00 != 0xdc00 {
                let _ = write!(self.out, "\\X{{{c:x}}}");
                return 0;
            }
            c = (((c & 0x3ff) << 10) | (low & 0x3ff)) + 0x10000;
            let _ = write!(self.out, "\\x{{{c:x}}}");
            return 1;
        }

        // Malformed UTF-8 occurs when the check of the pattern was turned
        // off. A bad byte is not swallowed. It is printed with \X in place
        // of \x as an indication.
        if c & 0xc0 != 0xc0 {
            let _ = write!(self.out, "\\X{{{c:x}}}");
            return 0;
        }
        let additional = usize::from(UTF8_TABLE4[(c & 0x3f) as usize]);
        let mut shift = 6 * additional;
        c = (c & u32::from(UTF8_TABLE3[additional])) << shift;
        for i in 1..=additional {
            let next = self.unit(pos + i);
            if next & 0xc0 != 0x80 {
                let _ = write!(self.out, "\\X{{{c:x}}}");
                return i - 1;
            }
            shift -= 6;
            c |= (next & 0x3f) << shift;
        }
        let _ = write!(self.out, "\\x{{{c:x}}}");
        additional
    }

    /// Prints the code units of a string one by one, whatever the mode is.
    fn print_custring(&mut self, units: impl Iterator<Item = u32>) {
        for unit in units {
            if printable(unit) {
                self.out.push(unit as u8 as char);
            } else {
                let _ = write!(self.out, "\\x{{{unit:x}}}");
            }
        }
    }

    /// Prints the code units of a part of the code. A length that damaged
    /// code gives ends with the code.
    fn print_code_string(&mut self, start: usize, length: usize) {
        let code = self.listing.code;
        let end = start.saturating_add(length).min(code.len());
        let string = code.get(start..end).unwrap_or_default();
        self.print_custring(string.iter().map(|&unit| unit.to_u32()));
    }

    /// Prints the name of an entry of the table of names.
    fn print_name(&mut self, index: usize) {
        let table = NameTable::new(self.listing.name_table, self.listing.name_entry_size);
        let name = table.name(index);
        self.print_custring(name.iter().map(|&unit| unit.to_u32()));
    }

    /// Prints a property item, which starts with `OP_PROP` or `OP_NOTPROP`.
    /// The pseudo-property `PT_CLIST` refers to a list of characters that
    /// are equivalent without regard to case.
    fn print_prop(&mut self, pos: usize, before: &str, after: &str) {
        let (op, ptype, value) = (self.at(pos), self.at(pos + 1), self.at(pos + 2));
        if ptype != PT_CLIST {
            let script = if ptype == PT_SC { "script:" } else { "" };
            let name = capitalized(get_ucpname(ptype, value));
            let _ = write!(self.out, "{before}{} {script}{name}{after}", op_name(op));
        } else {
            let not = if op == OP_PROP { "" } else { "not " };
            let _ = write!(self.out, "{before}{not}clist");
            let set = UCD_CASELESS_SETS.get(usize::from(value)..).unwrap_or(&[]);
            for c in set.iter().take_while(|&&c| c < NOTACHAR) {
                let _ = write!(self.out, " {c:04x}");
            }
            self.out.push_str(after);
        }
    }

    /// An item of a list of characters, of two or of four bytes in the
    /// byte order of the machine. A read outside of the lists gives
    /// nothing.
    fn list_item(&self, pos: &mut usize, wide: bool) -> Option<u32> {
        let width = if wide { 4 } else { 2 };
        let bytes = self.listing.char_lists.get(*pos..*pos + width)?;
        *pos += width;
        Some(match *bytes {
            [a, b] => u32::from(u16::from_ne_bytes([a, b])),
            [a, b, c, d] => u32::from_ne_bytes([a, b, c, d]),
            _ => return None,
        })
    }

    /// Prints the characters and the ranges of the lists of characters of
    /// a class. `pos` is at the value that describes the lists, which has
    /// two code units in 8 bits and one in the wide modes.
    fn print_char_list(&mut self, pos: usize) {
        let (kind, link) = if U::WIDTH == 8 {
            ((self.unit(pos) << 8) | self.unit(pos + 1), pos + 2)
        } else {
            (self.unit(pos), pos + 1)
        };
        let mut kind = kind & XCL_TYPE_MASK;
        let offset = self.get(link) << 1;
        let Some(mut next_char) = self.listing.char_lists.len().checked_sub(offset) else {
            return;
        };

        const NO_RANGE: u32 = u32::MAX;
        let mut char_list_add = XCL_CHAR_LIST_LOW_16_ADD;
        let mut range_start = NO_RANGE;
        let mut list_ind = 0;
        if kind & XCL_BEGIN_WITH_RANGE != 0 {
            range_start = XCL_CHAR_LIST_LOW_16_START;
        }

        while kind > 0 {
            let wide = list_ind > 1;
            let mut item_count = kind & XCL_ITEM_COUNT_MASK;
            if item_count == XCL_ITEM_COUNT_MASK {
                let Some(count) = self.list_item(&mut next_char, wide) else {
                    return;
                };
                item_count = count;
            }

            for _ in 0..item_count {
                let Some(item) = self.list_item(&mut next_char, wide) else {
                    return;
                };
                let c = char_list_add.wrapping_add(item >> XCL_CHAR_SHIFT);
                if item & XCL_CHAR_END != 0 {
                    if range_start < c {
                        let _ = write!(self.out, "\\x{{{range_start:x}}}-");
                    }
                    let _ = write!(self.out, "\\x{{{c:x}}}");
                    range_start = NO_RANGE;
                } else {
                    range_start = c;
                }
            }

            list_ind += 1;
            kind >>= XCL_TYPE_BIT_LEN;

            if range_start == NO_RANGE {
                if kind & XCL_BEGIN_WITH_RANGE != 0 {
                    range_start = match list_ind {
                        1 => XCL_CHAR_LIST_HIGH_16_START,
                        2 => XCL_CHAR_LIST_LOW_32_START,
                        _ => XCL_CHAR_LIST_HIGH_32_START,
                    };
                }
            } else if kind & XCL_BEGIN_WITH_RANGE == 0 {
                // A range that is open at the end of a list ends with the
                // last character of the list.
                let range_end = match list_ind {
                    1 => XCL_CHAR_LIST_LOW_16_END,
                    2 => XCL_CHAR_LIST_HIGH_16_END,
                    3 => XCL_CHAR_LIST_LOW_32_END,
                    _ => XCL_CHAR_LIST_HIGH_32_END,
                };
                let _ = write!(self.out, "\\x{{{range_start:x}}}-\\x{{{range_end:x}}}");
                range_start = NO_RANGE;
            }

            char_list_add = match list_ind {
                1 => XCL_CHAR_LIST_HIGH_16_ADD,
                2 => XCL_CHAR_LIST_LOW_32_ADD,
                _ => XCL_CHAR_LIST_HIGH_32_ADD,
            };
        }
    }

    /// Prints the bitmap of 32 bytes of a class as characters and ranges.
    fn print_map(&mut self, pos: usize, negated: bool) {
        // The bytes of the bitmap lie in the order of memory in any width.
        let units = self.listing.code.get(pos..).unwrap_or_default();
        let mut map = [0u8; MAP_SIZE];
        for (index, byte) in map.iter_mut().enumerate() {
            *byte = U::byte_of(units, index).unwrap_or(0);
            if negated {
                *byte ^= 255;
            }
        }
        let has = |c: usize| map[c / 8] & (1 << (c & 7)) != 0;
        let special =
            |c: usize| c == usize::from(b'-') || c == usize::from(b'\\') || c == usize::from(b']');

        let mut first = true;
        let mut i = 0;
        while i < 256 {
            if has(i) {
                let mut j = i;
                while j + 1 < 256 && has(j + 1) {
                    j += 1;
                }
                if special(i) || (first && i == usize::from(b'^')) {
                    self.out.push('\\');
                }
                self.print_map_char(i);
                first = false;
                if j > i {
                    if j != i + 1 {
                        self.out.push('-');
                    }
                    if special(j) {
                        self.out.push('\\');
                    }
                    self.print_map_char(j);
                }
                i = j;
            }
            i += 1;
        }
    }

    fn print_map_char(&mut self, c: usize) {
        if printable(c as u32) {
            self.out.push(c as u8 as char);
        } else {
            let _ = write!(self.out, "\\x{c:02x}");
        }
    }

    /// Prints a class. `kind` is `OP_CLASS`, `OP_NCLASS` or `OP_XCLASS`
    /// and `pos` is the place after the opcode.
    ///
    /// A negative class has a bitmap of the characters that it accepts. It
    /// is printed inverted after a circumflex, for clarity.
    fn print_class(&mut self, kind: u8, pos: usize, before: &str, after: &str) {
        let (printmap, negated, mut ccode) = if kind == OP_XCLASS {
            let flags = self.at(pos + U::LINK_SIZE);
            (
                flags & XCL_MAP != 0,
                flags & XCL_NOT != 0,
                pos + U::LINK_SIZE + 1,
            )
        } else {
            (true, kind == OP_NCLASS, pos)
        };

        let _ = write!(self.out, "{before}[{}", if negated { "^" } else { "" });
        if printmap {
            self.print_map(ccode, negated);
            ccode += U::CLASS_MAP_SIZE;
        }

        // An extended class always has more data.
        if kind == OP_XCLASS {
            // The data ends where the item ends, which guards a listing of
            // damaged code against an endless loop.
            let end = pos + self.get(pos).saturating_sub(1);
            while ccode < end {
                let ch = self.unit(ccode);
                ccode += 1;
                if ch == u32::from(XCL_END) {
                    break;
                }
                if ch >= U::XCL_LIST {
                    self.print_char_list(ccode - 1);
                    break;
                }
                match ch as u8 {
                    XCL_PROP | XCL_NOTPROP => {
                        let not = if ch == u32::from(XCL_NOTPROP) {
                            "^"
                        } else {
                            ""
                        };
                        let (ptype, pvalue) = (self.at(ccode), self.at(ccode + 1));
                        ccode += 2;
                        match ptype {
                            PT_PXGRAPH => {
                                let _ = write!(self.out, "[:{not}graph:]");
                            }
                            PT_PXPRINT => {
                                let _ = write!(self.out, "[:{not}print:]");
                            }
                            PT_PXPUNCT => {
                                let _ = write!(self.out, "[:{not}punct:]");
                            }
                            PT_PXXDIGIT => {
                                let _ = write!(self.out, "[:{not}xdigit:]");
                            }
                            _ => {
                                let letter = if not.is_empty() { 'p' } else { 'P' };
                                let name = capitalized(get_ucpname(ptype, pvalue));
                                let _ = write!(self.out, "\\{letter}{{{name}}}");
                            }
                        }
                    }
                    _ => {
                        ccode += 1 + self.print_char(ccode);
                        if ch == u32::from(XCL_RANGE) {
                            self.out.push('-');
                            ccode += 1 + self.print_char(ccode);
                        }
                    }
                }
            }
        }

        let _ = write!(self.out, "]{after}");
    }

    /// Prints the repeat that follows a class or a back reference, if one
    /// does. Returns the length of the repeat item.
    fn print_class_ref_repeat(&mut self, ccode: usize) -> usize {
        let op = self.at(ccode);
        match op {
            OP_CRSTAR | OP_CRMINSTAR | OP_CRPLUS | OP_CRMINPLUS | OP_CRQUERY | OP_CRMINQUERY
            | OP_CRPOSSTAR | OP_CRPOSPLUS | OP_CRPOSQUERY => {
                self.out.push_str(op_name(op));
                op_length::<U>(op)
            }
            OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                let min = self.get(ccode + 1);
                let max = self.get(ccode + 1 + U::IMM2_SIZE);
                if max == 0 {
                    let _ = write!(self.out, "{{{min},}}");
                } else {
                    let _ = write!(self.out, "{{{min},{max}}}");
                }
                if op == OP_CRMINRANGE {
                    self.out.push('?');
                } else if op == OP_CRPOSRANGE {
                    self.out.push('+');
                }
                op_length::<U>(op)
            }
            _ => 0,
        }
    }

    /// The column with the offset of an item, or with spaces.
    fn print_offset(&mut self, offset: usize) {
        if self.print_lengths {
            let _ = write!(self.out, "{offset:3} ");
        } else {
            self.out.push_str("    ");
        }
    }

    /// Prints the repeat count of an item in braces. `exact` tells that the
    /// count is no upper limit.
    fn print_counted(&mut self, pos: usize, exact: bool) {
        self.out.push('{');
        if !exact {
            self.out.push_str("0,");
        }
        let _ = write!(self.out, "{}}}", self.get(pos + 1));
    }

    /// Prints the items of an `OP_ECLASS`. Returns the place of the item
    /// that follows it.
    fn print_eclass(&mut self, pos: usize) -> usize {
        let end = pos + self.get(pos + 1);
        self.out.push_str("    eclass[\n");
        let mut ccode = pos + 1 + U::LINK_SIZE + 1;
        if self.at(ccode - 1) & ECL_MAP != 0 {
            // The characters 1 to 6 are of no use in a class. When their
            // bits are set, the bitmap was made by negation.
            let units = self.listing.code.get(ccode..).unwrap_or_default();
            let print_negated = U::byte_of(units, 0).unwrap_or(0) & 0x7e == 0x7e;
            let _ = write!(
                self.out,
                "          bitmap: [{}",
                if print_negated { "^" } else { "" }
            );
            self.print_map(ccode, print_negated);
            self.out.push_str("]\n");
            ccode += U::CLASS_MAP_SIZE;
        } else {
            self.out.push_str("          no bitmap\n");
        }

        while ccode < end {
            self.print_offset(ccode);
            match self.at(ccode) {
                ECL_AND => self.out.push_str("      AND\n"),
                ECL_OR => self.out.push_str("      OR\n"),
                ECL_XOR => self.out.push_str("      XOR\n"),
                ECL_NOT => self.out.push_str("      NOT\n"),
                ECL_XCLASS => {
                    self.print_class(OP_XCLASS, ccode + 1, "      xclass: ", "\n");
                    ccode += self.get(ccode + 1).max(1);
                    continue;
                }
                _ => self.out.push_str("      UNEXPECTED\n"),
            }
            ccode += 1;
        }
        self.out.push_str("        ]");
        end
    }

    fn print(&mut self) {
        let mut code = 0;
        loop {
            let op = self.at(code);
            let mut flag = "  ";
            let mut extra = 0;
            self.print_offset(code);

            match op {
                OP_END => {
                    let _ = writeln!(self.out, "    {}", op_name(op));
                    self.out.push_str(FRAME);
                    return;
                }

                OP_CHAR | OP_CHARI => {
                    self.out
                        .push_str(if op == OP_CHAR { "    " } else { " /i " });
                    while self.at(code) == op {
                        code += 1;
                        code += 1 + self.print_char(code);
                    }
                    self.out.push('\n');
                    continue;
                }

                OP_CBRA | OP_CBRAPOS | OP_SCBRA | OP_SCBRAPOS => {
                    self.print_offset(self.get(code + 1));
                    let number = self.get(code + 1 + U::LINK_SIZE);
                    let _ = write!(self.out, "{} {number}", op_name(op));
                }

                OP_BRA | OP_BRAPOS | OP_SBRA | OP_SBRAPOS | OP_KETRMAX | OP_KETRMIN
                | OP_KETRPOS | OP_ALT | OP_KET | OP_ASSERT | OP_ASSERT_NOT | OP_ASSERTBACK
                | OP_ASSERTBACK_NOT | OP_ASSERT_NA | OP_ASSERTBACK_NA | OP_ASSERT_SCS | OP_ONCE
                | OP_SCRIPT_RUN | OP_COND | OP_SCOND | OP_RECURSE => {
                    self.print_offset(self.get(code + 1));
                    self.out.push_str(op_name(op));
                }

                OP_CLOSE => {
                    let _ = write!(self.out, "    {} {}", op_name(op), self.get(code + 1));
                }

                OP_CREF | OP_REVERSE | OP_VREVERSE => {
                    let _ = write!(self.out, "{:3} {}", self.get(code + 1), op_name(op));
                    if op == OP_VREVERSE {
                        let _ = write!(self.out, " {}", self.get(code + 1 + U::IMM2_SIZE));
                    }
                }

                OP_DNCREF | OP_DNRREF => {
                    let _ = write!(self.out, " {flag} {}<", op_name(op));
                    self.print_name(self.get(code + 1));
                    let _ = write!(self.out, ">{}", self.get(code + 1 + U::IMM2_SIZE));
                }

                OP_RREF => {
                    let number = self.get(code + 1);
                    if number == RREF_ANY as usize {
                        let _ = write!(self.out, "    {} any", op_name(op));
                    } else {
                        let _ = write!(self.out, "    {} {number}", op_name(op));
                    }
                }

                OP_STAR..=OP_POSQUERY | OP_STARI..=OP_POSQUERYI | OP_TYPESTAR..=OP_TYPEPOSQUERY
                    if !matches!(
                        op,
                        OP_EXACT
                            | OP_UPTO
                            | OP_MINUPTO
                            | OP_POSUPTO
                            | OP_EXACTI
                            | OP_UPTOI
                            | OP_MINUPTOI
                            | OP_POSUPTOI
                            | OP_TYPEEXACT
                            | OP_TYPEUPTO
                            | OP_TYPEMINUPTO
                            | OP_TYPEPOSUPTO
                    ) =>
                {
                    if (OP_STARI..=OP_POSQUERYI).contains(&op) {
                        flag = "/i";
                    }
                    let _ = write!(self.out, " {flag} ");
                    if op >= OP_TYPESTAR {
                        let item = self.at(code + 1);
                        if item == OP_PROP || item == OP_NOTPROP {
                            self.print_prop(code + 1, "", " ");
                            extra = 2;
                        } else {
                            self.out.push_str(op_name(item));
                        }
                    } else {
                        extra = self.print_char(code + 1);
                    }
                    self.out.push_str(op_name(op));
                }

                OP_EXACT | OP_UPTO | OP_MINUPTO | OP_POSUPTO | OP_EXACTI | OP_UPTOI
                | OP_MINUPTOI | OP_POSUPTOI => {
                    if matches!(op, OP_EXACTI | OP_UPTOI | OP_MINUPTOI | OP_POSUPTOI) {
                        flag = "/i";
                    }
                    let _ = write!(self.out, " {flag} ");
                    extra = self.print_char(code + 1 + U::IMM2_SIZE);
                    self.print_counted(code, matches!(op, OP_EXACT | OP_EXACTI));
                    if matches!(op, OP_MINUPTO | OP_MINUPTOI) {
                        self.out.push('?');
                    } else if matches!(op, OP_POSUPTO | OP_POSUPTOI) {
                        self.out.push('+');
                    }
                }

                OP_TYPEEXACT | OP_TYPEUPTO | OP_TYPEMINUPTO | OP_TYPEPOSUPTO => {
                    let item = self.at(code + 1 + U::IMM2_SIZE);
                    if item == OP_PROP || item == OP_NOTPROP {
                        self.print_prop(code + 1 + U::IMM2_SIZE, "    ", " ");
                        extra = 2;
                    } else {
                        let _ = write!(self.out, "    {}", op_name(item));
                    }
                    self.print_counted(code, op == OP_TYPEEXACT);
                    if op == OP_TYPEMINUPTO {
                        self.out.push('?');
                    } else if op == OP_TYPEPOSUPTO {
                        self.out.push('+');
                    }
                }

                OP_NOT | OP_NOTI => {
                    if op == OP_NOTI {
                        flag = "/i";
                    }
                    let _ = write!(self.out, " {flag} [^");
                    extra = self.print_char(code + 1);
                    self.out.push_str("] (not)");
                }

                OP_NOTEXACT | OP_NOTUPTO | OP_NOTMINUPTO | OP_NOTPOSUPTO | OP_NOTEXACTI
                | OP_NOTUPTOI | OP_NOTMINUPTOI | OP_NOTPOSUPTOI => {
                    if matches!(
                        op,
                        OP_NOTEXACTI | OP_NOTUPTOI | OP_NOTMINUPTOI | OP_NOTPOSUPTOI
                    ) {
                        flag = "/i";
                    }
                    let _ = write!(self.out, " {flag} [^");
                    extra = self.print_char(code + 1 + U::IMM2_SIZE);
                    self.out.push(']');
                    self.print_counted(code, matches!(op, OP_NOTEXACT | OP_NOTEXACTI));
                    if matches!(op, OP_NOTMINUPTO | OP_NOTMINUPTOI) {
                        self.out.push('?');
                    } else if matches!(op, OP_NOTPOSUPTO | OP_NOTPOSUPTOI) {
                        self.out.push('+');
                    }
                    self.out.push_str(" (not)");
                }

                OP_NOTSTAR..=OP_NOTPOSQUERY | OP_NOTSTARI..=OP_NOTPOSQUERYI => {
                    if (OP_NOTSTARI..=OP_NOTPOSQUERYI).contains(&op) {
                        flag = "/i";
                    }
                    let _ = write!(self.out, " {flag} [^");
                    extra = self.print_char(code + 1);
                    let _ = write!(self.out, "]{} (not)", op_name(op));
                }

                OP_REF | OP_REFI => {
                    if op == OP_REFI {
                        flag = "/i";
                    }
                    let _ = write!(self.out, " {flag} \\g{{{}}}", self.get(code + 1));
                    let caseless = if op == OP_REFI {
                        self.at(code + 1 + U::IMM2_SIZE)
                    } else {
                        0
                    };
                    if caseless != 0 {
                        let _ = write!(self.out, " 0x{caseless:02x}");
                    }
                    extra = self.print_class_ref_repeat(code + op_length::<U>(op));
                }

                OP_DNREF | OP_DNREFI => {
                    if op == OP_DNREFI {
                        flag = "/i";
                    }
                    let _ = write!(self.out, " {flag} \\k<");
                    self.print_name(self.get(code + 1));
                    let _ = write!(self.out, ">{}", self.get(code + 1 + U::IMM2_SIZE));
                    let caseless = if op == OP_DNREFI {
                        self.at(code + 1 + 2 * U::IMM2_SIZE)
                    } else {
                        0
                    };
                    if caseless != 0 {
                        let _ = write!(self.out, " 0x{caseless:02x}");
                    }
                    extra = self.print_class_ref_repeat(code + op_length::<U>(op));
                }

                OP_CALLOUT => {
                    let _ = write!(
                        self.out,
                        "    {} {} {} {}",
                        op_name(op),
                        self.at(code + 1 + 2 * U::LINK_SIZE),
                        self.get(code + 1),
                        self.get(code + 1 + U::LINK_SIZE)
                    );
                }

                OP_CALLOUT_STR => {
                    let delimiter = self.at(code + 1 + 4 * U::LINK_SIZE);
                    let _ = write!(self.out, "    {} {}", op_name(op), delimiter as char);
                    extra = self.get(code + 1 + 2 * U::LINK_SIZE);
                    let start = code + 2 + 4 * U::LINK_SIZE;
                    // The length of the string is kept in a code unit in
                    // the original.
                    let length = extra.wrapping_sub(3 + 4 * U::LINK_SIZE);
                    let length = U::from_u32(length as u32).to_u32() as usize;
                    self.print_code_string(start, length);
                    // A string that starts with a brace ends with the other
                    // brace. Every other delimiter ends its own string.
                    let closing = if delimiter == b'{' { b'}' } else { delimiter };
                    let _ = write!(
                        self.out,
                        "{} {} {} {}",
                        closing as char,
                        self.get(code + 1 + 3 * U::LINK_SIZE),
                        self.get(code + 1),
                        self.get(code + 1 + U::LINK_SIZE)
                    );
                }

                OP_PROP | OP_NOTPROP => self.print_prop(code, "    ", ""),

                OP_ECLASS => {
                    extra = self.get(code + 1);
                    let after = self.print_eclass(code);
                    extra += self.print_class_ref_repeat(after);
                }

                OP_CLASS | OP_NCLASS | OP_XCLASS => {
                    if op == OP_XCLASS {
                        extra = self.get(code + 1);
                    }
                    self.print_class(op, code + 1, "    ", "");
                    extra += self.print_class_ref_repeat(code + op_length::<U>(op) + extra);
                }

                OP_MARK | OP_COMMIT_ARG | OP_PRUNE_ARG | OP_SKIP_ARG | OP_THEN_ARG => {
                    let _ = write!(self.out, "    {} ", op_name(op));
                    let length = self.unit(code + 1) as usize;
                    self.print_code_string(code + 2, length);
                    extra += length;
                }

                // Anything else is an item without data, with a flag for
                // two of them.
                _ => {
                    if op == OP_CIRCM || op == OP_DOLLM {
                        flag = "/m";
                    }
                    let _ = write!(self.out, " {flag} {}", op_name(op));
                }
            }

            // An item of damaged code can have no length. The listing goes
            // on with the next byte.
            code += (op_length::<U>(op) + extra).max(1);
            self.out.push('\n');
        }
    }
}

/// Writes the listing of a compiled pattern, `pcre2_printint()`. With
/// `print_lengths` the offsets and the lengths of the items are shown.
/// Without them a listing does not depend on the link size.
pub fn print_code<U: CodeUnit>(out: &mut Vec<u8>, listing: &Listing<U>, print_lengths: bool) {
    let mut printer = Printer {
        listing,
        out: String::new(),
        print_lengths,
    };
    printer.print();
    out.extend_from_slice(printer.out.as_bytes());
}
