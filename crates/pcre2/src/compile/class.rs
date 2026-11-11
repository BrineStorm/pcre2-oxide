//! Character classes in the code generator. After pcre2_compile_class.c.
//!
//! A class becomes a map of the characters below 256, or an extended class
//! with a map and a list of items for properties and for characters from
//! 256 on. The ranges of characters from 256 on, which need UTF mode in
//! this library, are absent so far, and so are the classes with set
//! operators.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::errors::*;
use super::escape::{
    ESC_d, ESC_h, ESC_p, ESC_s, ESC_v, ESC_w, ESC_D, ESC_H, ESC_P, ESC_S, ESC_V, ESC_W,
};
use super::generate::Generator;
use super::meta::*;
use crate::config::LINK_SIZE;
use crate::consts::*;
use crate::internal::*;

/// An extended class is needed.
const XCLASS_REQUIRED: u32 = 0x1;
/// The class has characters below 256.
const XCLASS_HAS_8BIT_CHARS: u32 = 0x2;
/// The class has properties.
const XCLASS_HAS_PROPS: u32 = 0x4;
/// The class matches every character from 256 on.
const XCLASS_HIGH_ANY: u32 = 0x10;

/// The numbers of the POSIX classes whose properties have no `\p` form.
const PC_GRAPH: usize = 8;
const PC_PRINT: usize = 9;
const PC_PUNCT: usize = 10;

/// The horizontal white space characters, in order, `hspace_list`.
pub(super) const HSPACE_LIST: [u32; 20] = [
    0x09, 0x20, 0xa0, 0x1680, 0x180e, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004, 0x2005, 0x2006,
    0x2007, 0x2008, 0x2009, 0x200a, 0x202f, 0x205f, 0x3000, NOTACHAR,
];

/// The vertical white space characters, in order, `vspace_list`.
pub(super) const VSPACE_LIST: [u32; 8] = [0x0a, 0x0b, 0x0c, 0x0d, 0x85, 0x2028, 0x2029, NOTACHAR];

/// How the map of a POSIX class is made of the maps of the character
/// tables, in the order of the names of the classes. An entry has the
/// first map, a second map or nothing, and an option. The second map is
/// added when the option is not negative and taken away otherwise. An
/// option of 1 or -1 takes vertical space away and one of 2 or -2 the
/// underscore. `posix_class_maps` of the original.
const POSIX_CLASS_MAPS: [(usize, Option<usize>, i32); 14] = [
    (CBIT_WORD, Some(CBIT_DIGIT), -2), // alpha
    (CBIT_LOWER, None, 0),             // lower
    (CBIT_UPPER, None, 0),             // upper
    (CBIT_WORD, None, 2),              // alnum - word without underscore
    (CBIT_PRINT, Some(CBIT_CNTRL), 0), // ascii
    (CBIT_SPACE, None, 1),             // blank - a GNU extension
    (CBIT_CNTRL, None, 0),             // cntrl
    (CBIT_DIGIT, None, 0),             // digit
    (CBIT_GRAPH, None, 0),             // graph
    (CBIT_PRINT, None, 0),             // print
    (CBIT_PUNCT, None, 0),             // punct
    (CBIT_SPACE, None, 0),             // space
    (CBIT_WORD, None, 0),              // word - a Perl extension
    (CBIT_XDIGIT, None, 0),            // xdigit
];

/// Sets the bit of a character in a map.
fn setbit(classbits: &mut [u8; 32], c: u32) {
    classbits[(c as usize / 8) & 31] |= 1 << (c & 7);
}

/// Sets the bits of the characters below 256 that have a property, or
/// that lack it when `negated` is set. `_pcre2_update_classbits()` of the
/// original. The function that matches an extended class tests the
/// properties the same way.
pub(super) fn update_classbits(ptype: u32, pdata: u32, negated: bool, classbits: &mut [u8; 32]) {
    if ptype == u32::from(PT_ANY) {
        if !negated {
            classbits.fill(0xff);
        }
        return;
    }

    for c in 0..256u32 {
        let prop = get_ucd(c);
        let chartype = prop.chartype;
        let gentype = UCP_GENTYPE[usize::from(chartype)];
        let mut set_bit = match ptype as u8 {
            PT_LAMP => chartype == UCP_LU || chartype == UCP_LL || chartype == UCP_LT,
            PT_GC => u32::from(gentype) == pdata,
            PT_PC => u32::from(chartype) == pdata,
            PT_SC => u32::from(prop.script) == pdata,
            PT_SCX => {
                u32::from(prop.script) == pdata
                    || UCD_SCRIPT_SETS
                        .get(prop.scriptx()..)
                        .is_some_and(|map| mapbit(map, pdata))
            }
            PT_ALNUM => gentype == UCP_L || gentype == UCP_N,
            // The spaces of Perl and of POSIX are the same.
            PT_SPACE | PT_PXSPACE => {
                matches!(c, 0x09 | 0x20 | 0xa0 | 0x0a..=0x0d | 0x85) || gentype == UCP_Z
            }
            PT_WORD => {
                gentype == UCP_L || gentype == UCP_N || chartype == UCP_MN || chartype == UCP_PC
            }
            PT_UCNC => {
                c == u32::from(b'$') || c == u32::from(b'@') || c == u32::from(b'`') || c >= 0xa0
            }
            PT_BIDICL => u32::from(prop.bidiclass()) == pdata,
            PT_BOOL => UCD_BOOLPROP_SETS
                .get(prop.bprops()..)
                .is_some_and(|map| mapbit(map, pdata)),
            PT_PXGRAPH => gentype != UCP_Z && (gentype != UCP_C || chartype == UCP_CF),
            PT_PXPRINT => {
                chartype != UCP_ZL && chartype != UCP_ZP && (gentype != UCP_C || chartype == UCP_CF)
            }
            PT_PXPUNCT => gentype == UCP_P || (c < 128 && gentype == UCP_S),
            // PT_PXXDIGIT
            _ => u8::try_from(c).is_ok_and(|c| c.is_ascii_hexdigit()),
        };
        if negated {
            set_bit = !set_bit;
        }
        if set_bit {
            setbit(classbits, c);
        }
    }
}

impl Generator<'_, '_> {
    /// Adds a range of characters to the map of the class that is being
    /// built. `add_to_class()` of the original. In caseless matching the
    /// other cases below 256 are added as well.
    fn add_to_class(&mut self, options: u32, xoptions: u32, start: u32, end: u32) {
        let classbits_end = end.min(0xff);

        if options & PCRE2_CASELESS != 0 {
            if options & (PCRE2_UTF | PCRE2_UCP) != 0 {
                // With Unicode some characters below 256 have another case
                // from 256 on and the other way round. Here the cases
                // below 256 are added. The Turkish rules keep the letter i
                // apart.
                let turkish_i = xoptions
                    & (PCRE2_EXTRA_TURKISH_CASING | PCRE2_EXTRA_CASELESS_RESTRICT)
                    == PCRE2_EXTRA_TURKISH_CASING;
                if start < 128 {
                    for c in start..=classbits_end.min(127) {
                        if turkish_i && ucd_any_i(c) {
                            continue;
                        }
                        let other = u32::from(self.cb.fcc[c as usize]);
                        setbit(&mut self.classbits, other);
                    }
                }
                if classbits_end >= 128 {
                    for c in start.max(128)..=classbits_end {
                        let other = ucd_othercase(c);
                        if other <= 0xff {
                            setbit(&mut self.classbits, other);
                        }
                    }
                }
            } else {
                for c in start..=classbits_end {
                    let other = u32::from(self.cb.fcc[c as usize]);
                    setbit(&mut self.classbits, other);
                }
            }
        }

        for c in start..=classbits_end {
            setbit(&mut self.classbits, c);
        }
    }

    /// Adds the characters below 256 of a list in order to the map, range
    /// by range. `add_list_to_class()` of the original.
    fn add_list_to_class(&mut self, options: u32, xoptions: u32, list: &[u32]) {
        let mut p = 0;
        while list[p] < 256 {
            let mut n = 0;
            while list[p + n + 1] == list[p] + n as u32 + 1 {
                n += 1;
            }
            self.add_to_class(options, xoptions, list[p], list[p + n]);
            p += n + 1;
        }
    }

    /// Adds the characters below 256 that a list in order lacks to the
    /// map. `add_not_list_to_class()` of the original.
    fn add_not_list_to_class(&mut self, options: u32, xoptions: u32, list: &[u32]) {
        let mut p = 0;
        if list[0] > 0 {
            self.add_to_class(options, xoptions, 0, list[0] - 1);
        }
        while list[p] < 256 {
            while list[p + 1] == list[p] + 1 {
                p += 1;
            }
            let end = if list[p + 1] > 255 {
                255
            } else {
                list[p + 1] - 1
            };
            self.add_to_class(options, xoptions, list[p] + 1, end);
            p += 1;
        }
    }

    /// Compiles a class without set operators into one item, which is a
    /// class, a negated class, an extended class or the opcode for any
    /// character. `_pcre2_compile_class_not_nested()` of the original.
    ///
    /// `start_ptr` is the index of the first item of the class in the
    /// parsed pattern. Returns the index of the item that ends the class.
    /// `pcode` is the index in the code, which is moved after the item.
    pub(super) fn compile_class_not_nested(
        &mut self,
        options: u32,
        xoptions: u32,
        start_ptr: usize,
        pcode: &mut usize,
        negate_class: bool,
        lengthptr: &mut usize,
    ) -> Result<usize, i32> {
        let utf = options & PCRE2_UTF != 0;

        // In UTF mode the characters of the class are sorted into ranges
        // first. That part is absent so far.
        if utf {
            return Err(ERROR_NOT_IMPLEMENTED);
        }

        let mut pptr = start_ptr;
        let mut code = *pcode;
        let cbits = self.cb.cbits;

        // A negated item such as \S in an extended class turns the class
        // around at the end, so that the characters from 256 on come out
        // right.
        let mut should_flip_negation = false;
        let mut xclass_props = 0;
        // Where the items of an extended class go.
        let mut class_uchardata = code + LINK_SIZE + 2;

        // The map is built apart, because a class with one character does
        // not use it.
        self.classbits = [0; 32];

        loop {
            let mut meta = self.at(pptr);
            pptr += 1;

            match meta_code(meta) {
                // A POSIX class such as [:alpha:].
                META_POSIX | META_POSIX_NEG => {
                    let local_negate = meta == META_POSIX_NEG;
                    let mut posix_class = self.at(pptr) as usize;
                    pptr += 1;
                    if local_negate {
                        should_flip_negation = true;
                    }

                    // In caseless matching upper and lower are alpha, which
                    // is the first of the three.
                    if options & PCRE2_CASELESS != 0 && posix_class <= 2 {
                        posix_class = 0;
                    }

                    // With PCRE2_UCP three classes stand for properties
                    // that \p cannot name. The parser turns them into
                    // properties itself, so this may never be reached.
                    if options & PCRE2_UCP != 0
                        && xoptions & PCRE2_EXTRA_ASCII_POSIX == 0
                        && matches!(posix_class, PC_GRAPH | PC_PRINT | PC_PUNCT)
                    {
                        let ptype = match posix_class {
                            PC_GRAPH => PT_PXGRAPH,
                            PC_PRINT => PT_PXPRINT,
                            _ => PT_PXPUNCT,
                        };
                        update_classbits(u32::from(ptype), 0, local_negate, &mut self.classbits);
                        if xclass_props & XCLASS_HIGH_ANY == 0 {
                            if self.lengthrun {
                                *lengthptr += 3;
                            } else {
                                let item = if local_negate { XCL_NOTPROP } else { XCL_PROP };
                                self.put(class_uchardata, item);
                                self.put(class_uchardata + 1, ptype);
                                self.put(class_uchardata + 2, 0);
                                class_uchardata += 3;
                            }
                            xclass_props |= XCLASS_REQUIRED | XCLASS_HAS_PROPS;
                        }
                        continue;
                    }

                    // The map of the class is made apart, because maps are
                    // added to it and taken away from it, which must not
                    // touch the bits of the class so far.
                    let Some(&(first, second, tabopt)) = POSIX_CLASS_MAPS.get(posix_class) else {
                        return Err(ERR89);
                    };
                    let mut pbits = [0u8; 32];
                    pbits.copy_from_slice(&cbits[first..first + 32]);
                    if let Some(second) = second {
                        for (bits, &other) in pbits.iter_mut().zip(&cbits[second..second + 32]) {
                            if tabopt >= 0 {
                                *bits |= other;
                            } else {
                                *bits &= !other;
                            }
                        }
                    }

                    // The characters that the option takes away, which are
                    // vertical space or the underscore.
                    match tabopt.abs() {
                        1 => pbits[1] &= !0x3c,
                        2 => pbits[11] &= 0x7f,
                        _ => {}
                    }

                    for (bits, &posix) in self.classbits.iter_mut().zip(&pbits) {
                        *bits |= if local_negate { !posix } else { posix };
                    }
                    xclass_props |= XCLASS_HAS_8BIT_CHARS;
                    continue;
                }

                // A literal that is as big as the codes of a parsed
                // pattern.
                META_BIGVALUE => {
                    meta = self.at(pptr);
                    pptr += 1;
                }

                META_ESCAPE => {
                    let escape = meta_data(meta) as i32;
                    match escape {
                        ESC_d | ESC_D | ESC_w | ESC_W | ESC_s | ESC_S => {
                            let (table, negated) = match escape {
                                ESC_d => (CBIT_DIGIT, false),
                                ESC_D => (CBIT_DIGIT, true),
                                ESC_w => (CBIT_WORD, false),
                                ESC_W => (CBIT_WORD, true),
                                ESC_s => (CBIT_SPACE, false),
                                _ => (CBIT_SPACE, true),
                            };
                            if negated {
                                should_flip_negation = true;
                            }
                            for (bits, &other) in
                                self.classbits.iter_mut().zip(&cbits[table..table + 32])
                            {
                                *bits |= if negated { !other } else { other };
                            }
                        }

                        // The lists of white space are added without
                        // caseless matching, which would only waste time.
                        ESC_h => self.add_list_to_class(
                            options & !PCRE2_CASELESS,
                            xoptions,
                            &HSPACE_LIST,
                        ),
                        ESC_H => self.add_not_list_to_class(
                            options & !PCRE2_CASELESS,
                            xoptions,
                            &HSPACE_LIST,
                        ),
                        ESC_v => self.add_list_to_class(
                            options & !PCRE2_CASELESS,
                            xoptions,
                            &VSPACE_LIST,
                        ),
                        ESC_V => self.add_not_list_to_class(
                            options & !PCRE2_CASELESS,
                            xoptions,
                            &VSPACE_LIST,
                        ),

                        // A property. Its characters below 256 go into the
                        // map, and the property goes into the list of an
                        // extended class.
                        ESC_p | ESC_P => {
                            let data = self.at(pptr);
                            pptr += 1;
                            let ptype = data >> 16;
                            let pdata = data & 0xffff;

                            if ptype == u32::from(PT_ANY) {
                                if escape == ESC_p {
                                    self.classbits = [0xff; 32];
                                }
                                continue;
                            }
                            update_classbits(ptype, pdata, escape == ESC_P, &mut self.classbits);
                            if xclass_props & XCLASS_HIGH_ANY == 0 {
                                if self.lengthrun {
                                    *lengthptr += 3;
                                } else {
                                    let item = if escape == ESC_p {
                                        XCL_PROP
                                    } else {
                                        XCL_NOTPROP
                                    };
                                    self.put(class_uchardata, item);
                                    self.put(class_uchardata + 1, ptype as u8);
                                    self.put(class_uchardata + 2, pdata as u8);
                                    class_uchardata += 3;
                                }
                                xclass_props |= XCLASS_REQUIRED | XCLASS_HAS_PROPS;
                            }
                            continue;
                        }
                        _ => {}
                    }

                    // Every class escape but a property has a character
                    // below 256.
                    xclass_props |= XCLASS_HAS_8BIT_CHARS;
                    continue;
                }

                // Anything else that is no literal ends the class.
                _ => {
                    if meta >= META_END {
                        break;
                    }
                }
            }

            // A literal character, which may start a range. The parser
            // checked the order of a range and the place of its hyphen.
            let c = meta;
            if c == u32::from(b'\r') || c == u32::from(b'\n') {
                self.cb.external_flags |= PCRE2_HASCRORLF;
            }

            let next = self.at(pptr);
            let mut d = c;
            if next == META_RANGE_LITERAL || next == META_RANGE_ESCAPED {
                d = self.at(pptr + 1);
                pptr += 2;
                if d == META_BIGVALUE {
                    d = self.at(pptr);
                    pptr += 1;
                }
                if d == u32::from(b'\r') || d == u32::from(b'\n') {
                    self.cb.external_flags |= PCRE2_HASCRORLF;
                }
            }
            xclass_props |= XCLASS_HAS_8BIT_CHARS;
            self.add_to_class(options, xoptions, c, d);
        }

        // With properties the class is an extended one. It has its length,
        // its flags, the map when the class has characters below 256, and
        // the list of its items.
        if xclass_props & XCLASS_REQUIRED != 0 {
            let previous = code;
            self.put(class_uchardata, XCL_END);
            class_uchardata += 1;
            self.put(code, OP_XCLASS);
            code += 1 + LINK_SIZE;
            let mut flags = if negate_class { XCL_NOT } else { 0 };
            if xclass_props & XCLASS_HAS_PROPS != 0 {
                flags |= XCL_HASPROP;
            }

            if xclass_props & XCLASS_HAS_8BIT_CHARS != 0 {
                if negate_class {
                    for bits in &mut self.classbits {
                        *bits = !*bits;
                    }
                }
                // The list moves up to make room for the map.
                self.put(code, flags | XCL_MAP);
                code += 1;
                self.copy_code(code, code + 32, class_uchardata - code);
                for i in 0..32 {
                    self.put(code + i, self.classbits[i]);
                }
                code = class_uchardata + 32;
            } else {
                self.put(code, flags);
                code = class_uchardata;
            }

            self.put2(previous + 1, (code - previous) as u32);
            *pcode = code;
            return Ok(pptr - 1);
        }

        // A class of characters below 256. A negated item such as \S makes
        // it the kind of class that matches the characters from 256 on.
        if negate_class {
            for bits in &mut self.classbits {
                *bits = !*bits;
            }
        }

        // A class with every character is the opcode for any character.
        if self.classbits.iter().all(|&bits| bits == 0xff) {
            self.put(code, OP_ALLANY);
            *pcode = code + 1;
            return Ok(pptr - 1);
        }

        let op = if negate_class == should_flip_negation {
            OP_CLASS
        } else {
            OP_NCLASS
        };
        self.put(code, op);
        for i in 0..32 {
            self.put(code + 1 + i, self.classbits[i]);
        }
        *pcode = code + 33;
        Ok(pptr - 1)
    }
}
