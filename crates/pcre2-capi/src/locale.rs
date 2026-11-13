//! The character tables of the current locale of the C library, as
//! `pcre2_maketables()` of pcre2_maketables.c builds them. On Windows the
//! library is the universal C runtime, which programs of current compilers
//! use. Without the C library, as under Miri, the tables are those of the
//! C locale.

use std::ffi::c_int;

use pcre2_rs::internal::{
    CBITS_OFFSET, CBIT_CNTRL, CBIT_DIGIT, CBIT_GRAPH, CBIT_LOWER, CBIT_PRINT, CBIT_PUNCT,
    CBIT_SPACE, CBIT_UPPER, CBIT_WORD, CBIT_XDIGIT, CTYPES_OFFSET, CTYPE_DIGIT, CTYPE_LCLETTER,
    CTYPE_LETTER, CTYPE_SPACE, CTYPE_WORD, FCC_OFFSET, LCC_OFFSET, TABLES_LENGTH,
};

/// A function of `ctype.h`, such as `isalpha` or `tolower`.
type CtypeFn = unsafe extern "C" fn(c_int) -> c_int;

/// The functions of the C library that the tables come from.
struct Ctype {
    isalnum: CtypeFn,
    isalpha: CtypeFn,
    iscntrl: CtypeFn,
    isgraph: CtypeFn,
    islower: CtypeFn,
    isprint: CtypeFn,
    ispunct: CtypeFn,
    isspace: CtypeFn,
    isupper: CtypeFn,
    isxdigit: CtypeFn,
    tolower: CtypeFn,
    toupper: CtypeFn,
}

/// Looks up the functions of the C library by name.
macro_rules! ctype_from {
    ($lookup:expr) => {
        Some(Ctype {
            isalnum: $lookup(c"isalnum")?,
            isalpha: $lookup(c"isalpha")?,
            iscntrl: $lookup(c"iscntrl")?,
            isgraph: $lookup(c"isgraph")?,
            islower: $lookup(c"islower")?,
            isprint: $lookup(c"isprint")?,
            ispunct: $lookup(c"ispunct")?,
            isspace: $lookup(c"isspace")?,
            isupper: $lookup(c"isupper")?,
            isxdigit: $lookup(c"isxdigit")?,
            tolower: $lookup(c"tolower")?,
            toupper: $lookup(c"toupper")?,
        })
    };
}

#[cfg(all(windows, not(miri)))]
mod crt {
    use std::ffi::{c_char, c_void, CStr};

    use super::{Ctype, CtypeFn};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    /// A function of the universal C runtime. The library stays loaded.
    pub fn function(name: &CStr) -> Option<*mut c_void> {
        // SAFETY: the names end with a zero.
        let address = unsafe {
            let module = LoadLibraryA(c"ucrtbase.dll".as_ptr());
            if module.is_null() {
                return None;
            }
            GetProcAddress(module, name.as_ptr())
        };
        (!address.is_null()).then_some(address)
    }

    pub fn ctype() -> Option<Ctype> {
        let lookup = |name: &CStr| {
            // SAFETY: the functions of ctype.h have this type.
            function(name)
                .map(|address| unsafe { std::mem::transmute::<*mut c_void, CtypeFn>(address) })
        };
        ctype_from!(lookup)
    }
}

#[cfg(all(not(windows), not(miri)))]
mod crt {
    use std::ffi::{c_int, CStr};

    use super::{Ctype, CtypeFn};

    unsafe extern "C" {
        fn isalnum(c: c_int) -> c_int;
        fn isalpha(c: c_int) -> c_int;
        fn iscntrl(c: c_int) -> c_int;
        fn isgraph(c: c_int) -> c_int;
        fn islower(c: c_int) -> c_int;
        fn isprint(c: c_int) -> c_int;
        fn ispunct(c: c_int) -> c_int;
        fn isspace(c: c_int) -> c_int;
        fn isupper(c: c_int) -> c_int;
        fn isxdigit(c: c_int) -> c_int;
        fn tolower(c: c_int) -> c_int;
        fn toupper(c: c_int) -> c_int;
    }

    pub fn ctype() -> Option<Ctype> {
        let lookup = |name: &CStr| -> Option<CtypeFn> {
            Some(match name.to_bytes() {
                b"isalnum" => isalnum,
                b"isalpha" => isalpha,
                b"iscntrl" => iscntrl,
                b"isgraph" => isgraph,
                b"islower" => islower,
                b"isprint" => isprint,
                b"ispunct" => ispunct,
                b"isspace" => isspace,
                b"isupper" => isupper,
                b"isxdigit" => isxdigit,
                b"tolower" => tolower,
                _ => toupper,
            })
        };
        ctype_from!(lookup)
    }
}

#[cfg(miri)]
mod crt {
    pub fn ctype() -> Option<super::Ctype> {
        None
    }
}

/// `pcre2_maketables()` for the current locale of the C library.
pub fn locale_tables() -> [u8; TABLES_LENGTH] {
    let Some(ctype) = crt::ctype() else {
        return pcre2_rs::maketables();
    };
    // SAFETY: the functions accept the values of unsigned char.
    let is = |test: CtypeFn, c: usize| unsafe { test(c as c_int) } != 0;
    // A case function may give a value above 255, which leaves the
    // character alone, as in the original.
    // SAFETY: as above.
    let case = |convert: CtypeFn, c: usize| u8::try_from(unsafe { convert(c as c_int) });

    let mut tables = [0; TABLES_LENGTH];
    for c in 0..256 {
        let byte = c as u8;
        tables[LCC_OFFSET + c] = case(ctype.tolower, c).unwrap_or(byte);
        let flip = if is(ctype.islower, c) {
            ctype.toupper
        } else {
            ctype.tolower
        };
        tables[FCC_OFFSET + c] = case(flip, c).unwrap_or(byte);

        // A character may be alphanumeric without being a lower or an
        // upper case letter, so each class has its own test.
        let word = is(ctype.isalnum, c) || byte == b'_';
        // The decimal digits are 0 to 9 in every locale, as C requires.
        // The function of the universal C runtime also counts superscript
        // digits, the headers that the original is built with do not.
        let digit = byte.is_ascii_digit();
        let classes = [
            (CBIT_DIGIT, digit),
            (CBIT_UPPER, is(ctype.isupper, c)),
            (CBIT_LOWER, is(ctype.islower, c)),
            (CBIT_WORD, word),
            (CBIT_SPACE, is(ctype.isspace, c)),
            (CBIT_XDIGIT, is(ctype.isxdigit, c)),
            (CBIT_GRAPH, is(ctype.isgraph, c)),
            (CBIT_PRINT, is(ctype.isprint, c)),
            (CBIT_PUNCT, is(ctype.ispunct, c)),
            (CBIT_CNTRL, is(ctype.iscntrl, c)),
        ];
        for (class, member) in classes {
            if member {
                tables[CBITS_OFFSET + class + c / 8] |= 1 << (c & 7);
            }
        }

        let types = [
            (CTYPE_SPACE, is(ctype.isspace, c)),
            (CTYPE_LETTER, is(ctype.isalpha, c)),
            (CTYPE_LCLETTER, is(ctype.islower, c)),
            (CTYPE_DIGIT, digit),
            (CTYPE_WORD, word),
        ];
        tables[CTYPES_OFFSET + c] = types
            .into_iter()
            .filter(|&(_, member)| member)
            .fold(0, |all, (flag, _)| all | flag);
    }
    tables
}

#[cfg(all(test, windows, not(miri)))]
mod tests {
    use std::ffi::{c_char, c_int, CStr};

    use super::*;
    use pcre2_rs::internal::DEFAULT_TABLES;

    #[test]
    fn tables_follow_the_locale_of_the_c_runtime() {
        /// `LC_CTYPE` of the universal C runtime.
        const LC_CTYPE: c_int = 2;
        type SetLocale = unsafe extern "C" fn(c_int, *const c_char) -> *mut c_char;
        let address = crt::function(c"setlocale").unwrap();
        // SAFETY: `setlocale` has this type.
        let setlocale = unsafe { std::mem::transmute::<*mut std::ffi::c_void, SetLocale>(address) };
        // SAFETY: the names end with a zero. No other test sets a locale.
        let set = |name: &CStr| unsafe { !setlocale(LC_CTYPE, name.as_ptr()).is_null() };

        // A program starts in the C locale, whose tables are built in.
        assert_eq!(locale_tables(), DEFAULT_TABLES);
        assert!(set(c"French_France.1252"));
        let tables = locale_tables();
        assert!(set(c"C"));
        // In code page 1252, 0xc9 is an upper case E with an acute accent
        // and 0xe9 its lower case.
        assert_eq!(tables[LCC_OFFSET + 0xc9], 0xe9);
        assert_eq!(tables[FCC_OFFSET + 0xe9], 0xc9);
        assert_eq!(
            tables[CTYPES_OFFSET + 0xe9] & CTYPE_LCLETTER,
            CTYPE_LCLETTER
        );
        assert_eq!(locale_tables(), DEFAULT_TABLES);
    }
}
