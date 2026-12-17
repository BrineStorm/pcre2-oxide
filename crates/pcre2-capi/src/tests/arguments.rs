//! Calls with arguments that the original refuses, callouts that fail or
//! stop a match, and the end of a POSIX pattern. The expected values are
//! the answers of the library of the original to the same calls.

use std::ffi::{c_char, c_int, c_void};
use std::ptr;

use pcre2_oxide::raw::*;

use super::compiled;
use crate::compile::CodeBlock;
use crate::exports::{bits16, bits32, bits8};
use crate::matcher::CalloutBlockC;

/// A compile context with a limit on nested parentheses refuses a deeper
/// pattern at the parenthesis that goes over the limit, in each width,
/// pcre2_compile.c, parse_regex(), ERR19.
#[test]
fn parens_nest_limit_stops_compilation_in_each_width() {
    // The limit, the pattern and the offset of the error, or none for a
    // pattern that compiles.
    const CASES: [(u32, &str, Option<usize>); 6] = [
        (2, "((a))", None),
        (2, "(((a)))", Some(3)),
        (2, "(?:(?=(a)))", Some(7)),
        (2, "((a)(b))((c))(((d", Some(16)),
        (0, "a", None),
        (0, "(a)", Some(1)),
    ];
    macro_rules! check {
        ($bits:ident, $unit:ty) => {{
            // SAFETY: the context and the patterns live through the calls.
            unsafe {
                let context = $bits::compile_context_create(ptr::null());
                for (limit, pattern, refused) in CASES {
                    assert_eq!($bits::set_parens_nest_limit(context, limit), 0);
                    let units: Vec<$unit> = pattern.bytes().map(<$unit>::from).collect();
                    let (mut error, mut offset) = (0, 0);
                    let code = $bits::compile(
                        units.as_ptr(),
                        units.len(),
                        0,
                        &mut error,
                        &mut offset,
                        context,
                    );
                    match refused {
                        None => assert!(!code.is_null(), "{pattern}"),
                        Some(at) => {
                            assert!(code.is_null(), "{pattern}");
                            assert_eq!(
                                (error, offset),
                                (PCRE2_ERROR_PARENTHESES_NEST_TOO_DEEP, at),
                                "{pattern}"
                            );
                        }
                    }
                    $bits::code_free(code);
                }
                $bits::compile_context_free(context);
            }
        }};
    }
    check!(bits8, u8);
    check!(bits16, u16);
    check!(bits32, u32);
}

/// A 16-bit pattern as an argument of the 8-bit functions.
unsafe fn other_width() -> *mut CodeBlock<u16> {
    // SAFETY: the pattern is one unit.
    let code = unsafe { bits16::compile([0x61u16].as_ptr(), 1, 0, &mut 0, &mut 0, ptr::null()) };
    assert!(!code.is_null());
    code
}

/// `pcre2_match()` gives the error of the first check that fails and keeps
/// it in the match data. The pattern is looked at last, pcre2_match.c,
/// pcre2_match(), "Plausibility checks".
#[test]
fn match_checks_its_arguments_in_the_order_of_the_original() {
    let zeros = [0u64; 64];
    // SAFETY: the patterns, the subject and the block live through the
    // calls, and the block of zeros is larger than the header of a pattern.
    unsafe {
        let code = compiled(b"a", ptr::null()).cast_const();
        let wide = other_width();
        let other = wide.cast_const().cast::<CodeBlock<u8>>();
        let no_pattern = zeros.as_ptr().cast::<CodeBlock<u8>>();
        let data = bits8::match_data_create(1, ptr::null());
        let text = b"xa".as_ptr();
        assert_eq!(
            bits8::match_(code, text, 2, 0, 0, ptr::null_mut(), ptr::null()),
            PCRE2_ERROR_NULL
        );
        // The pattern, the subject, its length, the offset, the options and
        // the result.
        let cases = [
            (ptr::null(), text, 2, 0, 0, PCRE2_ERROR_NULL),
            (code, ptr::null(), 2, 0, 0, PCRE2_ERROR_NULL),
            // A null subject of no length is an empty string.
            (code, ptr::null(), 0, 0, 0, PCRE2_ERROR_NOMATCH),
            (code, text, 2, 0, PCRE2_DFA_RESTART, PCRE2_ERROR_BADOPTION),
            (
                code,
                text,
                2,
                0,
                PCRE2_SUBSTITUTE_GLOBAL,
                PCRE2_ERROR_BADOPTION,
            ),
            (code, text, 2, 3, 0, PCRE2_ERROR_BADOFFSET),
            (code, text, 2, 2, 0, PCRE2_ERROR_NOMATCH),
            // Null comes before the options, the options before the offset,
            // and both before the magic number and the width.
            (
                ptr::null(),
                text,
                2,
                0,
                PCRE2_SUBSTITUTE_GLOBAL,
                PCRE2_ERROR_NULL,
            ),
            (
                code,
                text,
                2,
                3,
                PCRE2_SUBSTITUTE_GLOBAL,
                PCRE2_ERROR_BADOPTION,
            ),
            (
                other,
                text,
                2,
                0,
                PCRE2_SUBSTITUTE_GLOBAL,
                PCRE2_ERROR_BADOPTION,
            ),
            (other, text, 2, 3, 0, PCRE2_ERROR_BADOFFSET),
            (no_pattern, text, 2, 3, 0, PCRE2_ERROR_BADOFFSET),
            (other, text, 2, 0, 0, PCRE2_ERROR_BADMODE),
            (no_pattern, text, 2, 0, 0, PCRE2_ERROR_BADMAGIC),
        ];
        for (i, (pattern, subject, length, offset, options, error)) in cases.into_iter().enumerate()
        {
            assert_eq!(bits8::match_(code, text, 2, 0, 0, data, ptr::null()), 1);
            assert_eq!(
                bits8::match_(pattern, subject, length, offset, options, data, ptr::null()),
                error,
                "case {i}"
            );
            assert_eq!((*data).rc, error, "case {i}");
        }
        bits8::match_data_free(data);
        bits16::code_free(wide);
        bits8::code_free(code.cast_mut());
    }
}

/// `pcre2_dfa_match()` has the checks of `pcre2_match()` with the
/// workspace among them. A null workspace is refused with the null
/// pattern, and a small one after the options and before the offset,
/// pcre2_dfa_match.c, pcre2_dfa_match(), "Plausibility checks".
#[test]
fn dfa_match_checks_its_arguments_in_the_order_of_the_original() {
    let zeros = [0u64; 64];
    let mut workspace = [0 as c_int; 30];
    // SAFETY: the patterns, the subject, the block and the workspace live
    // through the calls, and the block of zeros is larger than the header
    // of a pattern.
    unsafe {
        let code = compiled(b"a", ptr::null()).cast_const();
        let wide = other_width();
        let other = wide.cast_const().cast::<CodeBlock<u8>>();
        let no_pattern = zeros.as_ptr().cast::<CodeBlock<u8>>();
        let data = bits8::match_data_create(1, ptr::null());
        let text = b"xa".as_ptr();
        let room = workspace.as_mut_ptr();
        assert_eq!(
            bits8::dfa_match(code, text, 2, 0, 0, ptr::null_mut(), ptr::null(), room, 30),
            PCRE2_ERROR_NULL
        );
        // The pattern, the subject, its length, the offset, the options,
        // the workspace, its size and the result.
        let cases = [
            (ptr::null(), text, 2, 0, 0, room, 30, PCRE2_ERROR_NULL),
            (code, text, 2, 0, 0, ptr::null_mut(), 30, PCRE2_ERROR_NULL),
            (code, ptr::null(), 2, 0, 0, room, 30, PCRE2_ERROR_NULL),
            // A null subject of no length is an empty string.
            (code, ptr::null(), 0, 0, 0, room, 30, PCRE2_ERROR_NOMATCH),
            (
                code,
                text,
                2,
                0,
                PCRE2_SUBSTITUTE_GLOBAL,
                room,
                30,
                PCRE2_ERROR_BADOPTION,
            ),
            (code, text, 2, 0, 0, room, 19, PCRE2_ERROR_DFA_WSSIZE),
            (code, text, 2, 0, 0, room, 0, PCRE2_ERROR_DFA_WSSIZE),
            // Twenty integers are enough for this pattern.
            (code, text, 2, 0, 0, room, 20, 1),
            (code, text, 2, 3, 0, room, 30, PCRE2_ERROR_BADOFFSET),
            // Null comes before the options, the options before the size of
            // the workspace, the size before the offset, and all of them
            // before the magic number and the width.
            (
                code,
                text,
                2,
                0,
                PCRE2_SUBSTITUTE_GLOBAL,
                ptr::null_mut(),
                30,
                PCRE2_ERROR_NULL,
            ),
            (
                code,
                text,
                2,
                0,
                PCRE2_SUBSTITUTE_GLOBAL,
                room,
                19,
                PCRE2_ERROR_BADOPTION,
            ),
            (code, text, 2, 3, 0, room, 19, PCRE2_ERROR_DFA_WSSIZE),
            (other, text, 2, 0, 0, room, 19, PCRE2_ERROR_DFA_WSSIZE),
            (no_pattern, text, 2, 0, 0, room, 19, PCRE2_ERROR_DFA_WSSIZE),
            (other, text, 2, 3, 0, room, 30, PCRE2_ERROR_BADOFFSET),
            (other, text, 2, 0, 0, room, 30, PCRE2_ERROR_BADMODE),
            (no_pattern, text, 2, 0, 0, room, 30, PCRE2_ERROR_BADMAGIC),
        ];
        for (i, (pattern, subject, length, offset, options, room, wscount, result)) in
            cases.into_iter().enumerate()
        {
            assert_eq!(bits8::match_(code, text, 2, 0, 0, data, ptr::null()), 1);
            assert_eq!(
                bits8::dfa_match(
                    pattern,
                    subject,
                    length,
                    offset,
                    options,
                    data,
                    ptr::null(),
                    room,
                    wscount
                ),
                result,
                "case {i}"
            );
            assert_eq!((*data).rc, result, "case {i}");
        }
        bits8::match_data_free(data);
        bits16::code_free(wide);
        bits8::code_free(code.cast_mut());
    }
}

/// `pcre2_substitute()` checks the pattern first. Then it refuses a partial
/// match before it looks at the strings, then a null string or buffer that
/// has a length, then a missing block for a match that the caller made. The
/// offset is checked after them. An error of the pattern leaves the length
/// as it was, other errors leave `PCRE2_UNSET` in it,
/// pcre2_substitute.c, pcre2_substitute().
#[test]
fn substitute_checks_its_arguments_in_the_order_of_the_original() {
    let zeros = [0u64; 64];
    // SAFETY: the patterns, the strings, the block and the buffer live
    // through the calls, and the block of zeros is larger than the header
    // of a pattern.
    unsafe {
        let code = compiled(b"a", ptr::null()).cast_const();
        let wide = other_width();
        let other = wide.cast_const().cast::<CodeBlock<u8>>();
        let no_pattern = zeros.as_ptr().cast::<CodeBlock<u8>>();
        let data = bits8::match_data_create(1, ptr::null());
        let (text, with) = (b"xa".as_ptr(), b"b".as_ptr());
        let (no_text, no_data) = (ptr::null::<u8>(), ptr::null_mut());
        let partial_only = PCRE2_PARTIAL_HARD | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY;
        // The pattern, the subject with its length, the offset, the
        // options, the match data, the replacement with its length, the
        // result and the text in the buffer.
        let cases = [
            (code, (text, 2), 0, 0, data, (with, 1), 1, "xb"),
            (
                code,
                (text, 2),
                0,
                PCRE2_PARTIAL_SOFT,
                data,
                (with, 1),
                PCRE2_ERROR_BADOPTION,
                "",
            ),
            (
                code,
                (text, 2),
                0,
                PCRE2_PARTIAL_HARD,
                data,
                (with, 1),
                PCRE2_ERROR_BADOPTION,
                "",
            ),
            (code, (text, 2), 0, partial_only, data, (with, 1), 1, "b"),
            (
                code,
                (text, 2),
                0,
                PCRE2_PARTIAL_SOFT,
                data,
                (no_text, 1),
                PCRE2_ERROR_BADOPTION,
                "",
            ),
            (
                code,
                (text, 2),
                0,
                0,
                data,
                (no_text, 1),
                PCRE2_ERROR_NULL,
                "",
            ),
            // A null string of no length is an empty string.
            (code, (text, 2), 0, 0, data, (no_text, 0), 1, "x"),
            (
                code,
                (no_text, 2),
                0,
                0,
                data,
                (with, 1),
                PCRE2_ERROR_NULL,
                "",
            ),
            (code, (no_text, 0), 0, 0, data, (with, 1), 0, ""),
            (
                code,
                (no_text, 2),
                0,
                0,
                data,
                (no_text, 1),
                PCRE2_ERROR_NULL,
                "",
            ),
            (
                code,
                (text, 2),
                0,
                PCRE2_SUBSTITUTE_MATCHED,
                no_data,
                (with, 1),
                PCRE2_ERROR_NULL,
                "",
            ),
            // Without match data the function makes a block of its own.
            (code, (text, 2), 0, 0, no_data, (with, 1), 1, "xb"),
            (
                code,
                (text, 2),
                3,
                0,
                data,
                (with, 1),
                PCRE2_ERROR_BADOFFSET,
                "",
            ),
            (
                code,
                (text, 2),
                3,
                0,
                no_data,
                (with, 1),
                PCRE2_ERROR_BADOFFSET,
                "",
            ),
            // An option that the match refuses.
            (
                code,
                (text, 2),
                0,
                PCRE2_DFA_RESTART,
                data,
                (with, 1),
                PCRE2_ERROR_BADOPTION,
                "",
            ),
            // The pattern is checked before anything else.
            (
                other,
                (text, 2),
                0,
                0,
                data,
                (with, 1),
                PCRE2_ERROR_BADMODE,
                "",
            ),
            (
                no_pattern,
                (text, 2),
                0,
                0,
                data,
                (with, 1),
                PCRE2_ERROR_BADMAGIC,
                "",
            ),
            (
                other,
                (text, 2),
                3,
                0,
                data,
                (with, 1),
                PCRE2_ERROR_BADMODE,
                "",
            ),
            (
                other,
                (text, 2),
                0,
                PCRE2_PARTIAL_SOFT,
                data,
                (with, 1),
                PCRE2_ERROR_BADMODE,
                "",
            ),
            (
                other,
                (no_text, 2),
                0,
                0,
                data,
                (with, 1),
                PCRE2_ERROR_BADMODE,
                "",
            ),
        ];
        let mut buffer = [0u8; 16];
        for (i, (pattern, subject, offset, options, block, replacement, result, output)) in
            cases.into_iter().enumerate()
        {
            let mut length = buffer.len();
            let rc = bits8::substitute(
                pattern,
                subject.0,
                subject.1,
                offset,
                options,
                block,
                ptr::null(),
                replacement.0,
                replacement.1,
                buffer.as_mut_ptr(),
                &mut length,
            );
            assert_eq!(rc, result, "case {i}");
            if rc == PCRE2_ERROR_BADMODE || rc == PCRE2_ERROR_BADMAGIC {
                assert_eq!(length, buffer.len(), "case {i}");
            } else if rc < 0 {
                assert_eq!(length, PCRE2_UNSET, "case {i}");
            } else {
                assert_eq!(&buffer[..length], output.as_bytes(), "case {i}");
            }
        }

        // A null pattern or place for the length is refused first.
        let mut length = buffer.len();
        let call = |pattern, offset, output: *mut u8, length: *mut usize| {
            bits8::substitute(
                pattern,
                text,
                2,
                offset,
                PCRE2_SUBSTITUTE_OVERFLOW_LENGTH,
                data,
                ptr::null(),
                with,
                1,
                output,
                length,
            )
        };
        let output = buffer.as_mut_ptr();
        assert_eq!(call(code, 0, output, ptr::null_mut()), PCRE2_ERROR_NULL);
        assert_eq!(call(ptr::null(), 3, output, &mut length), PCRE2_ERROR_NULL);
        assert_eq!(length, 16);

        // A null buffer with no room asks for the length of the result.
        assert_eq!(
            call(code, 0, ptr::null_mut(), &mut length),
            PCRE2_ERROR_NULL
        );
        assert_eq!(length, PCRE2_UNSET);
        length = 0;
        assert_eq!(
            call(code, 0, ptr::null_mut(), &mut length),
            PCRE2_ERROR_NOMEMORY
        );
        assert_eq!(length, 3);

        bits8::match_data_free(data);
        bits16::code_free(wide);
        bits8::code_free(code.cast_mut());
    }
}

/// The functions for serialized data check their pointers before the
/// count of patterns, and the header of the data in the order of its
/// fields, pcre2_serialize.c.
#[test]
fn serialization_checks_its_arguments_like_the_original() {
    // SAFETY: the pattern and the data live through the calls, and the
    // places for the results have the room that the counts ask for.
    unsafe {
        let code = compiled(b"a", ptr::null()).cast_const();
        let codes = [code, code];
        let list = codes.as_ptr();
        let (mut bytes, mut size) = (ptr::null_mut::<u8>(), 0usize);
        let general = ptr::null();

        // pcre2_serialize_encode().
        assert_eq!(
            bits8::serialize_encode(ptr::null(), 1, &mut bytes, &mut size, general),
            PCRE2_ERROR_NULL
        );
        assert_eq!(
            bits8::serialize_encode(list, 1, ptr::null_mut(), &mut size, general),
            PCRE2_ERROR_NULL
        );
        assert_eq!(
            bits8::serialize_encode(list, 1, &mut bytes, ptr::null_mut(), general),
            PCRE2_ERROR_NULL
        );
        for count in [0, -1] {
            assert_eq!(
                bits8::serialize_encode(list, count, &mut bytes, &mut size, general),
                PCRE2_ERROR_BADDATA
            );
        }
        assert_eq!(
            bits8::serialize_encode(ptr::null(), 0, &mut bytes, &mut size, general),
            PCRE2_ERROR_NULL
        );
        let holes = [code, ptr::null()];
        assert_eq!(
            bits8::serialize_encode(holes.as_ptr(), 2, &mut bytes, &mut size, general),
            PCRE2_ERROR_NULL
        );
        assert!(bytes.is_null());
        assert_eq!(
            bits8::serialize_encode(list, 2, &mut bytes, &mut size, general),
            2
        );
        // The header has the magic number, the version, the sizes of a
        // code unit, of a pointer and of PCRE2_SIZE, and the count, each in
        // the byte order of the machine.
        let header = [0x50523253u32, 10 | 50 << 16, 1 | 8 << 8 | 8 << 16, 2];
        assert_eq!(
            std::slice::from_raw_parts(bytes, 16),
            header.map(u32::to_ne_bytes).concat()
        );
        assert_eq!(size, 1426);

        // pcre2_serialize_decode() and pcre2_serialize_get_number_of_codes().
        let mut decoded = [ptr::null_mut::<CodeBlock<u8>>(); 3];
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 1, ptr::null(), general),
            PCRE2_ERROR_NULL
        );
        assert_eq!(
            bits8::serialize_decode(ptr::null_mut(), 1, bytes, general),
            PCRE2_ERROR_NULL
        );
        for count in [0, -1] {
            assert_eq!(
                bits8::serialize_decode(decoded.as_mut_ptr(), count, bytes, general),
                PCRE2_ERROR_BADDATA
            );
        }
        assert_eq!(
            bits8::serialize_decode(ptr::null_mut(), 0, bytes, general),
            PCRE2_ERROR_NULL
        );
        assert_eq!(
            bits8::serialize_get_number_of_codes(ptr::null()),
            PCRE2_ERROR_NULL
        );
        assert_eq!(bits8::serialize_get_number_of_codes(bytes), 2);
        // A changed magic number, version or configuration.
        for (at, error) in [
            (0, PCRE2_ERROR_BADMAGIC),
            (4, PCRE2_ERROR_BADMODE),
            (8, PCRE2_ERROR_BADMODE),
        ] {
            let mut damaged = std::slice::from_raw_parts(bytes, size).to_vec();
            damaged[at] ^= 1;
            assert_eq!(
                bits8::serialize_decode(decoded.as_mut_ptr(), 1, damaged.as_ptr(), general),
                error
            );
            assert_eq!(
                bits8::serialize_get_number_of_codes(damaged.as_ptr()),
                error
            );
        }
        // A count that is not positive leaves the output alone.
        for count in [0i32, -1, i32::MIN] {
            let mut damaged = std::slice::from_raw_parts(bytes, size).to_vec();
            damaged[12..16].copy_from_slice(&count.to_ne_bytes());
            assert_eq!(
                bits8::serialize_decode(decoded.as_mut_ptr(), 1, damaged.as_ptr(), general),
                PCRE2_ERROR_BADSERIALIZEDDATA
            );
            assert_eq!(
                bits8::serialize_get_number_of_codes(damaged.as_ptr()),
                PCRE2_ERROR_BADSERIALIZEDDATA
            );
            assert!(decoded[0].is_null());
        }
        // The configuration of the data names the width of its patterns.
        let mut wide = ptr::null_mut();
        assert_eq!(
            bits16::serialize_decode(&mut wide, 1, bytes, general),
            PCRE2_ERROR_BADMODE
        );
        assert_eq!(
            bits16::serialize_get_number_of_codes(bytes),
            PCRE2_ERROR_BADMODE
        );
        assert!(decoded[0].is_null() && wide.is_null());
        // A count below or above that of the data gives the smaller one.
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 1, bytes, general),
            1
        );
        assert!(decoded[1].is_null());
        bits8::code_free(decoded[0]);
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 3, bytes, general),
            2
        );
        assert!(decoded[2].is_null());
        bits8::code_free(decoded[0]);
        bits8::code_free(decoded[1]);

        bits8::serialize_free(bytes);
        bits8::code_free(code.cast_mut());
    }
}

/// `pcre2_pattern_convert()` refuses a null pattern that has a length and
/// a null place for the length, then options that name no type, two types
/// or an unknown bit. An error that has the place for the length puts the
/// offset 0 there, pcre2_convert.c, pcre2_pattern_convert().
#[test]
fn pattern_convert_checks_its_arguments_like_the_original() {
    // SAFETY: the pattern and the places for the result live through the
    // calls.
    unsafe {
        let pattern = b"a*".as_ptr();
        let mut converted = ptr::null_mut::<u8>();
        assert_eq!(
            bits8::pattern_convert(
                pattern,
                2,
                PCRE2_CONVERT_GLOB,
                &mut converted,
                ptr::null_mut(),
                ptr::null()
            ),
            PCRE2_ERROR_NULL
        );
        let two_types = PCRE2_CONVERT_POSIX_BASIC | PCRE2_CONVERT_POSIX_EXTENDED;
        for (pattern, options, error) in [
            (ptr::null(), PCRE2_CONVERT_GLOB, PCRE2_ERROR_NULL),
            (pattern, 0, PCRE2_ERROR_BADOPTION),
            (pattern, two_types, PCRE2_ERROR_BADOPTION),
            (pattern, PCRE2_CONVERT_GLOB | 0x100, PCRE2_ERROR_BADOPTION),
            // The pattern is checked before the options.
            (ptr::null(), 0, PCRE2_ERROR_NULL),
        ] {
            let mut length = 77;
            assert_eq!(
                bits8::pattern_convert(
                    pattern,
                    2,
                    options,
                    &mut converted,
                    &mut length,
                    ptr::null()
                ),
                error
            );
            assert_eq!(length, 0);
            assert!(converted.is_null());
        }
        // A null pattern of no length is an empty pattern.
        let mut length = 77;
        assert_eq!(
            bits8::pattern_convert(
                ptr::null(),
                0,
                PCRE2_CONVERT_GLOB,
                &mut converted,
                &mut length,
                ptr::null()
            ),
            0
        );
        assert_eq!(
            std::slice::from_raw_parts(converted, length + 1),
            b"(?s)\\A\\z\0"
        );
        bits8::converted_pattern_free(converted);
        // Without a place for the result only the length comes back.
        assert_eq!(
            bits8::pattern_convert(
                pattern,
                2,
                PCRE2_CONVERT_GLOB,
                ptr::null_mut(),
                &mut length,
                ptr::null()
            ),
            0
        );
        // The default separator of a glob is a backslash on Windows and a
        // slash elsewhere, `default_convert_context` of the original.
        let expected: &[u8] = if cfg!(windows) {
            b"(?s)\\Aa(*COMMIT)[^\\\\]*+\\z"
        } else {
            b"(?s)\\Aa(*COMMIT)[^/]*+\\z"
        };
        assert_eq!(length, expected.len());
    }
}

/// `pcre2_jit_compile()` of a build without JIT answers the test of the
/// allocator before it looks at the pattern, then refuses a null pattern
/// and unknown options, and takes `PCRE2_JIT_INVALID_UTF` over into the
/// pattern before it fails, pcre2_jit_compile.c, pcre2_jit_compile(). The
/// copy of a null pattern is null, pcre2_compile.c, pcre2_code_copy().
#[test]
fn jit_compile_and_code_copy_check_their_arguments() {
    let mut workspace = [0 as c_int; 30];
    // SAFETY: the pattern, the subject, the block and the workspace live
    // through the calls.
    unsafe {
        let code = compiled(b"a", ptr::null());
        for pattern in [ptr::null_mut(), code] {
            assert_eq!(
                bits8::jit_compile(pattern, PCRE2_JIT_TEST_ALLOC),
                PCRE2_ERROR_JIT_UNSUPPORTED
            );
            assert_eq!(
                bits8::jit_compile(pattern, PCRE2_JIT_TEST_ALLOC | PCRE2_JIT_COMPLETE),
                PCRE2_ERROR_JIT_BADOPTION
            );
        }
        assert_eq!(
            bits8::jit_compile(ptr::null_mut(), PCRE2_JIT_COMPLETE),
            PCRE2_ERROR_NULL
        );
        // The pattern is checked before the options.
        assert_eq!(bits8::jit_compile(ptr::null_mut(), 0x8), PCRE2_ERROR_NULL);
        let all_options = || {
            let mut options = 0u32;
            assert_eq!(
                bits8::pattern_info(code, PCRE2_INFO_ALLOPTIONS, (&raw mut options).cast()),
                0
            );
            options
        };
        // Unknown options are refused before the pattern is changed.
        for options in [0x8, 0x8 | PCRE2_JIT_INVALID_UTF] {
            assert_eq!(bits8::jit_compile(code, options), PCRE2_ERROR_JIT_BADOPTION);
            assert_eq!(all_options(), 0);
        }
        assert_eq!(
            bits8::jit_compile(code, PCRE2_JIT_INVALID_UTF),
            PCRE2_ERROR_JIT_BADOPTION
        );
        assert_eq!(all_options(), PCRE2_MATCH_INVALID_UTF);

        // The DFA matcher refuses such a pattern after its checks of the
        // workspace and of the offset, pcre2_dfa_match.c,
        // pcre2_dfa_match(). The other matcher accepts it.
        let data = bits8::match_data_create(1, ptr::null());
        let text = b"xa".as_ptr();
        let room = workspace.as_mut_ptr();
        for (offset, wscount, error) in [
            (0, 30, PCRE2_ERROR_DFA_UINVALID_UTF),
            (0, 19, PCRE2_ERROR_DFA_WSSIZE),
            (3, 30, PCRE2_ERROR_BADOFFSET),
        ] {
            assert_eq!(
                bits8::dfa_match(code, text, 2, offset, 0, data, ptr::null(), room, wscount),
                error
            );
            assert_eq!((*data).rc, error);
        }
        assert_eq!(bits8::match_(code, text, 2, 0, 0, data, ptr::null()), 1);
        bits8::match_data_free(data);
        bits8::code_free(code);

        assert!(bits8::code_copy(ptr::null()).is_null());
        assert!(bits8::code_copy_with_tables(ptr::null()).is_null());
    }
}

/// One call of the callout of a test, as the number of the callout, the
/// start of the match and the position in the subject.
type Call = (u32, usize, usize);

/// What the callout of a test answers, and the calls that it saw.
struct Answer {
    /// The number of the callout that gives `result`. The others give 0.
    number: u32,
    result: c_int,
    calls: Vec<Call>,
}

unsafe extern "C" fn answering(block: *mut CalloutBlockC<u8>, data: *mut c_void) -> c_int {
    // SAFETY: the block comes from the match, and the data is the answer
    // of the test.
    let (block, answer) = unsafe { (&*block, &mut *data.cast::<Answer>()) };
    answer.calls.push((
        block.callout_number,
        block.start_match,
        block.current_position,
    ));
    if block.callout_number == answer.number {
        answer.result
    } else {
        0
    }
}

/// A match with a callout that answers for one number, as the result, the
/// offsets of the match and the calls.
unsafe fn with_callout(
    pattern: &[u8],
    subject: &[u8],
    dfa: bool,
    (number, result): (u32, c_int),
) -> (c_int, Vec<usize>, Vec<Call>) {
    let mut answer = Answer {
        number,
        result,
        calls: Vec::new(),
    };
    let mut workspace = [0 as c_int; 100];
    // SAFETY: the pattern, the subject, the blocks and the answer live
    // through the match.
    unsafe {
        let code = compiled(pattern, ptr::null());
        let data = bits8::match_data_create(4, ptr::null());
        let context = bits8::match_context_create(ptr::null());
        bits8::set_callout(context, Some(answering), (&raw mut answer).cast());
        let (text, length) = (subject.as_ptr(), subject.len());
        let rc = if dfa {
            let room = workspace.as_mut_ptr();
            bits8::dfa_match(code, text, length, 0, 0, data, context, room, 100)
        } else {
            bits8::match_(code, text, length, 0, 0, data, context)
        };
        // The block keeps the answer of a callout that stopped the match.
        assert_eq!((*data).rc, rc);
        let pairs = usize::try_from(rc).unwrap_or(0);
        let ovector =
            std::slice::from_raw_parts(bits8::get_ovector_pointer(data), 2 * pairs).to_vec();
        bits8::match_context_free(context);
        bits8::match_data_free(data);
        bits8::code_free(code);
        (rc, ovector, answer.calls)
    }
}

/// A positive answer of a callout fails the match at that point, which
/// then backtracks, and a negative answer stops the match, pcre2_match.c,
/// match(), OP_CALLOUT. An answer from PCRE2_ERROR_CALLOUT_MAX down is the
/// result, and the other codes of the library give PCRE2_ERROR_CALLOUT.
#[test]
fn a_callout_may_fail_or_stop_a_match() {
    let matched = |pattern, subject, answer| {
        // SAFETY: the strings are slices.
        unsafe { with_callout(pattern, subject, false, answer) }
    };
    let (first, second) = ((1, 1, 1), (2, 1, 1));

    // Without an answer the first alternative matches. With a positive
    // one the match goes on with the second.
    let pattern = b"(?C1)ab|(?C2)a";
    assert_eq!(
        matched(pattern, b"xab", (0, 0)),
        (1, vec![1, 3], vec![first])
    );
    for result in [1, 5] {
        assert_eq!(
            matched(pattern, b"xab", (1, result)),
            (1, vec![1, 2], vec![first, second])
        );
    }
    for (answer, result) in [
        (PCRE2_ERROR_CALLOUT, PCRE2_ERROR_CALLOUT),
        (-77, PCRE2_ERROR_CALLOUT),
        (PCRE2_ERROR_CALLOUT_MAX, PCRE2_ERROR_CALLOUT_MAX),
    ] {
        assert_eq!(
            matched(pattern, b"xab", (1, answer)),
            (result, vec![], vec![first])
        );
    }
    // The answer of no match stops the match as well, without a try at
    // the next start.
    assert_eq!(
        matched(pattern, b"xab", (1, PCRE2_ERROR_NOMATCH)),
        (PCRE2_ERROR_NOMATCH, vec![], vec![first])
    );

    let pattern = b"a+(?C1)b|(?C2)a(?C3)";
    assert_eq!(
        matched(pattern, b"aab", (0, 0)),
        (1, vec![0, 3], vec![(1, 0, 2)])
    );
    assert_eq!(
        matched(pattern, b"aab", (1, 1)),
        (1, vec![0, 1], vec![(1, 0, 2), (2, 0, 0), (3, 0, 1)])
    );
    assert_eq!(
        matched(pattern, b"aab", (1, PCRE2_ERROR_NOMATCH)),
        (PCRE2_ERROR_NOMATCH, vec![], vec![(1, 0, 2)])
    );
}

/// In a DFA match a positive answer of a callout drops the path of that
/// callout, and a negative answer ends the search, as in the other
/// matcher, pcre2_dfa_match.c, internal_dfa_match(), OP_CALLOUT.
#[test]
fn a_callout_may_fail_or_stop_a_dfa_match() {
    let matched = |pattern, subject, answer| {
        // SAFETY: the strings are slices.
        unsafe { with_callout(pattern, subject, true, answer) }
    };
    let both = vec![(1, 1, 1), (2, 1, 1)];

    let pattern = b"(?C1)ab|(?C2)a";
    assert_eq!(
        matched(pattern, b"xab", (0, 0)),
        (2, vec![1, 3, 1, 2], both.clone())
    );
    for result in [1, 5] {
        assert_eq!(
            matched(pattern, b"xab", (1, result)),
            (1, vec![1, 2], both.clone())
        );
        assert_eq!(
            matched(pattern, b"xab", (2, result)),
            (1, vec![1, 3], both.clone())
        );
    }
    for (answer, result) in [
        (PCRE2_ERROR_CALLOUT, PCRE2_ERROR_CALLOUT),
        (-77, PCRE2_ERROR_CALLOUT),
        (PCRE2_ERROR_CALLOUT_MAX, PCRE2_ERROR_CALLOUT_MAX),
        (PCRE2_ERROR_NOMATCH, PCRE2_ERROR_NOMATCH),
    ] {
        assert_eq!(
            matched(pattern, b"xab", (1, answer)),
            (result, vec![], vec![(1, 1, 1)])
        );
        assert_eq!(
            matched(pattern, b"xab", (2, answer)),
            (result, vec![], both.clone())
        );
    }

    let pattern = b"a+(?C1)b|(?C2)a(?C3)";
    let all = vec![(2, 0, 0), (3, 0, 1), (1, 0, 2)];
    assert_eq!(
        matched(pattern, b"aab", (0, 0)),
        (2, vec![0, 3, 0, 1], all.clone())
    );
    assert_eq!(
        matched(pattern, b"aab", (1, 1)),
        (1, vec![0, 1], all.clone())
    );
    assert_eq!(
        matched(pattern, b"aab", (2, 1)),
        (1, vec![0, 3], vec![(2, 0, 0), (1, 0, 2)])
    );
    assert_eq!(
        matched(pattern, b"aab", (3, 1)),
        (1, vec![0, 3], all.clone())
    );
    assert_eq!(
        matched(pattern, b"aab", (3, PCRE2_ERROR_CALLOUT)),
        (PCRE2_ERROR_CALLOUT, vec![], vec![(2, 0, 0), (3, 0, 1)])
    );
    // The answer of no match ends the search without a try at the second
    // start.
    assert_eq!(
        matched(pattern, b"aab", (1, PCRE2_ERROR_NOMATCH)),
        (PCRE2_ERROR_NOMATCH, vec![], all.clone())
    );
    assert_eq!(
        matched(pattern, b"aab", (2, PCRE2_ERROR_NOMATCH)),
        (PCRE2_ERROR_NOMATCH, vec![], vec![(2, 0, 0)])
    );
    assert_eq!(
        matched(pattern, b"aab", (3, PCRE2_ERROR_NOMATCH)),
        (PCRE2_ERROR_NOMATCH, vec![], vec![(2, 0, 0), (3, 0, 1)])
    );
}

/// With `REG_PEND` the pattern of `regcomp()` ends at `re_endp`, so it may
/// have a zero in it or stop before the zero of its string. Without the
/// flag the field is cleared, pcre2posix.c, pcre2_regcomp().
#[test]
fn regcomp_with_reg_pend_ends_the_pattern_at_re_endp() {
    use crate::exports::posix;
    use crate::posix::RegexT;
    use pcre2_oxide::raw::posix::{
        RegMatch, REG_EPAREN, REG_NOMATCH, REG_NOSPEC, REG_PEND, REG_STARTEND,
    };

    // Compiles a pattern, which has a zero after it, with `re_endp` after
    // `end` bytes of it. The field stays as it was with `REG_PEND`.
    let comp = |pattern: &[u8], end: usize, flags: c_int| {
        assert_eq!(pattern.last(), Some(&0));
        // SAFETY: the pattern has its zero, and the end lies in it.
        unsafe {
            let mut regex: RegexT = std::mem::zeroed();
            let start = pattern.as_ptr().cast::<c_char>();
            regex.re_endp = start.add(end);
            let rc = posix::regcomp(&mut regex, start, flags);
            let kept = if flags & REG_PEND != 0 {
                start.add(end)
            } else {
                ptr::null()
            };
            assert_eq!(regex.re_endp, kept);
            (rc, regex)
        }
    };
    // The first three pairs of a match in a string that has a zero after
    // it, or in the part of it that `REG_STARTEND` names.
    let exec = |regex: &RegexT, string: &[u8], part: Option<(c_int, c_int)>| {
        assert_eq!(string.last(), Some(&0));
        let mut matches = [RegMatch { rm_so: 0, rm_eo: 0 }; 3];
        let mut flags = 0;
        if let Some((rm_so, rm_eo)) = part {
            matches[0] = RegMatch { rm_so, rm_eo };
            flags = REG_STARTEND;
        }
        // SAFETY: the pattern was compiled, and the string has its zero.
        let rc = unsafe {
            posix::regexec(
                regex,
                string.as_ptr().cast(),
                3,
                matches.as_mut_ptr(),
                flags,
            )
        };
        match rc {
            0 => Ok(matches.map(|pair| (pair.rm_so, pair.rm_eo))),
            _ => Err(rc),
        }
    };
    let free = |mut regex: RegexT| {
        // SAFETY: the block comes from `comp` and is freed once.
        unsafe { posix::regfree(&mut regex) }
    };
    const UNSET: (c_int, c_int) = (-1, -1);

    // A zero in the pattern matches a zero in the string.
    let (rc, regex) = comp(b"a\0(b)\0", 5, REG_PEND);
    assert_eq!((rc, regex.re_nsub, regex.re_erroffset), (0, 1, usize::MAX));
    assert_eq!(
        exec(&regex, b"xa\0b\0", Some((0, 4))),
        Ok([(1, 4), (3, 4), UNSET])
    );
    assert_eq!(exec(&regex, b"xa\0b\0", None), Err(REG_NOMATCH));
    assert_eq!(exec(&regex, b"ab\0", None), Err(REG_NOMATCH));
    free(regex);
    // Without the flag the same pattern ends at its zero.
    let (rc, regex) = comp(b"a\0(b)\0", 5, 0);
    assert_eq!((rc, regex.re_nsub), (0, 0));
    assert_eq!(
        exec(&regex, b"xa\0b\0", Some((0, 4))),
        Ok([(1, 2), UNSET, UNSET])
    );
    free(regex);
    let (rc, regex) = comp(b"(a)(b)\0(c)\0", 10, REG_PEND);
    assert_eq!((rc, regex.re_nsub), (0, 3));
    assert_eq!(
        exec(&regex, b"ab\0c\0", Some((0, 4))),
        Ok([(0, 4), (0, 1), (1, 2)])
    );
    free(regex);
    let (rc, regex) = comp(b"a.\0c\0", 4, REG_PEND | REG_NOSPEC);
    assert_eq!(rc, 0);
    assert_eq!(
        exec(&regex, b"a.\0c\0", Some((0, 4))),
        Ok([(0, 4), UNSET, UNSET])
    );
    assert_eq!(exec(&regex, b"ab\0c\0", Some((0, 4))), Err(REG_NOMATCH));
    free(regex);

    // An end before the zero leaves out the rest of the string, which
    // would be an error here.
    let (rc, regex) = comp(b"abc(\0", 3, REG_PEND);
    assert_eq!((rc, regex.re_nsub, regex.re_erroffset), (0, 0, usize::MAX));
    assert_eq!(exec(&regex, b"xabc(\0", None), Ok([(1, 4), UNSET, UNSET]));
    free(regex);
    for flags in [REG_PEND, 0] {
        let (rc, regex) = comp(b"abc(\0", 4, flags);
        assert_eq!((rc, regex.re_erroffset), (REG_EPAREN, 4));
        assert!(regex.re_pcre2_code.is_null() && regex.re_match_data.is_null());
    }
    // The offset of an error is counted to the end of the pattern.
    let (rc, regex) = comp(b"a(b)c\0", 2, REG_PEND);
    assert_eq!((rc, regex.re_erroffset), (REG_EPAREN, 2));
    // An end at the start gives the empty pattern.
    let (rc, regex) = comp(b"a(b)c\0", 0, REG_PEND);
    assert_eq!((rc, regex.re_nsub), (0, 0));
    assert_eq!(exec(&regex, b"xyz\0", None), Ok([(0, 0), UNSET, UNSET]));
    free(regex);
}

/// The offset limit of the context and the options that a DFA match
/// refuses are looked at before the magic number and the width of the
/// pattern, pcre2_match() and pcre2_dfa_match().
#[test]
fn the_offset_limit_and_the_dfa_options_come_before_the_pattern() {
    let zeros = [0u64; 64];
    let mut workspace = [0 as c_int; 30];
    // SAFETY: the patterns, the subject, the block and the workspace live
    // through the calls, and the zeros are larger than the header of a
    // pattern.
    unsafe {
        let wide = other_width();
        let other = wide.cast_const().cast::<CodeBlock<u8>>();
        let no_pattern = zeros.as_ptr().cast::<CodeBlock<u8>>();
        let data = bits8::match_data_create(1, ptr::null());
        let context = bits8::match_context_create(ptr::null());
        let text = b"xab".as_ptr();
        for (limit, of_other, of_zeros) in [
            (
                10,
                PCRE2_ERROR_BADOFFSETLIMITVALUE,
                PCRE2_ERROR_BADOFFSETLIMITVALUE,
            ),
            (3, PCRE2_ERROR_BADMODE, PCRE2_ERROR_BADMAGIC),
        ] {
            bits8::set_offset_limit(context, limit);
            for (pattern, error) in [(other, of_other), (no_pattern, of_zeros)] {
                assert_eq!(bits8::match_(pattern, text, 3, 0, 0, data, context), error);
                assert_eq!((*data).rc, error);
                let room = workspace.as_mut_ptr();
                assert_eq!(
                    bits8::dfa_match(pattern, text, 3, 0, 0, data, context, room, 30),
                    error
                );
                assert_eq!((*data).rc, error);
            }
        }
        for pattern in [other, no_pattern] {
            let options = PCRE2_PARTIAL_SOFT | PCRE2_ENDANCHORED;
            let room = workspace.as_mut_ptr();
            assert_eq!(
                bits8::dfa_match(pattern, text, 3, 0, options, data, ptr::null(), room, 30),
                PCRE2_ERROR_BADOPTION
            );
        }
        bits8::match_context_free(context);
        bits8::match_data_free(data);
        bits16::code_free(wide);
    }
}

/// `pcre2_jit_compile()` looks at the magic number and the width of the
/// pattern, also without JIT, and leaves such a block as it is.
#[test]
fn jit_compile_refuses_a_block_that_is_no_pattern_of_its_width() {
    let mut zeros = [0u64; 64];
    // SAFETY: the pattern and the zeros live through the calls, and the
    // zeros are larger than the header of a pattern.
    unsafe {
        let wide = other_width();
        for options in [PCRE2_JIT_COMPLETE, PCRE2_JIT_INVALID_UTF, 0x8] {
            assert_eq!(
                bits8::jit_compile(wide.cast(), options),
                PCRE2_ERROR_BADMODE
            );
            assert_eq!(
                bits8::jit_compile(zeros.as_mut_ptr().cast(), options),
                PCRE2_ERROR_BADMAGIC
            );
        }
        let mut options = 1u32;
        assert_eq!(
            bits16::pattern_info(wide, PCRE2_INFO_ALLOPTIONS, (&raw mut options).cast()),
            0
        );
        assert_eq!(options, 0);
        bits16::code_free(wide);
    }
    assert_eq!(zeros, [0; 64]);
}

/// Null tables are not given to the functions of the caller,
/// pcre2_maketables_free().
#[test]
fn freeing_null_tables_calls_nothing() {
    use super::traced;
    let trace = traced::Trace::new();
    // SAFETY: the trace lives through the calls.
    unsafe {
        let general =
            bits8::general_context_create(Some(traced::malloc), Some(traced::free), trace.data());
        trace.take();
        bits8::maketables_free(general, ptr::null());
        bits8::maketables_free(ptr::null(), ptr::null());
        assert_eq!(trace.take(), "");
        bits8::general_context_free(general);
    }
}

/// A substitute callout gets the addresses of the subject and of the
/// buffer as the caller gave them, null and empty ones too.
#[test]
fn a_substitute_callout_gets_the_strings_of_the_caller() {
    use crate::substitute::SubstituteCalloutBlockC;
    unsafe extern "C" fn note<U>(
        block: *mut SubstituteCalloutBlockC<U>,
        seen: *mut c_void,
    ) -> c_int {
        // SAFETY: the data is the list of the test.
        unsafe {
            let block = &*block;
            (*seen.cast::<Vec<(usize, usize)>>()).push((block.input.addr(), block.output.addr()));
        }
        0
    }
    macro_rules! check {
        ($bits:ident, $unit:ty) => {{
            let pattern = [<$unit>::from(b'a'), <$unit>::from(b'*')];
            let subject = [<$unit>::from(b'b')];
            let mut buffer = [0 as $unit; 8];
            let text = subject.as_ptr();
            let into = buffer.as_mut_ptr();
            let mut seen: Vec<(usize, usize)> = Vec::new();
            // SAFETY: the strings, the blocks and the list live through
            // the calls.
            unsafe {
                let code = $bits::compile(pattern.as_ptr(), 2, 0, &mut 0, &mut 0, ptr::null());
                assert!(!code.is_null());
                let context = $bits::match_context_create(ptr::null());
                let data = (&raw mut seen).cast();
                $bits::set_substitute_callout(context, Some(note::<$unit>), data);
                let only = PCRE2_SUBSTITUTE_REPLACEMENT_ONLY;
                let sized = PCRE2_SUBSTITUTE_OVERFLOW_LENGTH | only;
                // The subject, the buffer, its size and the options.
                let cases = [
                    (text, 1, into, 8, 0),
                    (ptr::null(), 0, into, 8, 0),
                    (text, 0, into, 8, 0),
                    (text, 1, ptr::null_mut(), 0, sized),
                    (text, 1, into, 0, sized),
                ];
                for (i, (subject, length, buffer, size, options)) in cases.into_iter().enumerate() {
                    let mut size = size;
                    (*(&raw mut seen)).clear();
                    $bits::substitute(
                        code,
                        subject,
                        length,
                        0,
                        options,
                        ptr::null_mut(),
                        context,
                        ptr::null(),
                        0,
                        buffer,
                        &mut size,
                    );
                    assert_eq!(
                        *(&raw const seen),
                        [(subject.addr(), buffer.addr())],
                        "case {i}"
                    );
                }
                $bits::match_context_free(context);
                $bits::code_free(code);
            }
        }};
    }
    check!(bits8, u8);
    check!(bits16, u16);
    check!(bits32, u32);
}

/// The size of a buffer may say more than any object has, for a caller who
/// knows that the result is short. An error of the search for a group needs
/// no size, pcre2_substring_copy_bynumber().
#[test]
fn a_size_without_a_limit_and_a_missing_size_are_accepted() {
    // SAFETY: the pattern, the strings and the block live through the
    // calls, and the buffer has room for what they write.
    unsafe {
        let code = compiled(b"(a)(?<n>b)?", ptr::null());
        let data = bits8::match_data_create(3, ptr::null());
        let text = b"xa".as_ptr();
        assert_eq!(bits8::match_(code, text, 2, 0, 0, data, ptr::null()), 2);
        let mut buffer = [0xffu8; 200];
        let into = buffer.as_mut_ptr();
        let mut size = usize::MAX;
        assert_eq!(bits8::substring_copy_bynumber(data, 1, into, &mut size), 0);
        assert_eq!((size, *into, *into.add(1)), (1, b'a', 0));
        let none = ptr::null_mut();
        assert_eq!(
            bits8::substring_copy_bynumber(data, 7, ptr::null_mut(), none),
            PCRE2_ERROR_NOSUBSTRING
        );
        assert_eq!(
            bits8::substring_copy_bynumber(data, 2, ptr::null_mut(), none),
            PCRE2_ERROR_UNSET
        );
        assert_eq!(
            bits8::substring_copy_byname(data, c"n".as_ptr().cast(), ptr::null_mut(), none),
            PCRE2_ERROR_UNSET
        );
        // The library makes a slice of the whole size here. Miri refuses one
        // that is longer than the buffer, though nothing is written past it.
        if !cfg!(miri) {
            let mut size = usize::MAX - 1;
            let rc = bits8::substitute(
                code,
                text,
                2,
                0,
                0,
                ptr::null_mut(),
                ptr::null(),
                b"yz".as_ptr(),
                2,
                into,
                &mut size,
            );
            assert_eq!((rc, size), (1, 3));
            assert_eq!(std::slice::from_raw_parts(into, 4), b"xyz\0");
            let length = bits8::get_error_message(PCRE2_ERROR_NOMATCH, into, usize::MAX);
            let message = std::slice::from_raw_parts(into, length as usize);
            assert_eq!(message, b"no match");
        }
        bits8::match_data_free(data);
        bits8::code_free(code);
    }
}

/// The limit of the size of a pattern counts the lists of characters of its
/// classes in code units, pcre2_compile_class.c. The lists of this class
/// are longer than 65535 bytes.
#[test]
fn a_class_with_lists_over_64k_bytes_compiles_in_16_bits() {
    let mut pattern = vec![u16::from(b'[')];
    for i in 0..16500 {
        let c = char::from_u32(0x10000 + 3 * i).unwrap();
        pattern.extend(c.encode_utf16(&mut [0; 2]).iter());
    }
    pattern.push(u16::from(b']'));
    let (mut error, mut offset) = (0, 0);
    // SAFETY: the pattern, the subjects and the block live through the
    // calls.
    unsafe {
        let code = bits16::compile(
            pattern.as_ptr(),
            pattern.len(),
            PCRE2_UTF,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        assert!(!code.is_null(), "error {error} at {offset}");
        let data = bits16::match_data_create(1, ptr::null());
        for (c, rc) in [
            (0x10000 + 3 * 16499, 1),
            (0x10000 + 3 * 16499 - 1, PCRE2_ERROR_NOMATCH),
        ] {
            let mut units = [0; 2];
            char::from_u32(c).unwrap().encode_utf16(&mut units);
            assert_eq!(
                bits16::match_(code, units.as_ptr(), 2, 0, 0, data, ptr::null()),
                rc
            );
        }
        bits16::match_data_free(data);
        bits16::code_free(code);
    }
}

/// The functions that read the results of a match take a null pointer for
/// a block without results. The original reads through it.
#[test]
fn null_match_data_has_no_results() {
    macro_rules! check {
        ($($bits:ident)*) => {$({
            let (mut start, mut options) = (7, 7);
            // SAFETY: the functions accept a null pointer, and the two
            // numbers live through the call.
            unsafe {
                assert_eq!($bits::get_ovector_count(ptr::null()), 0);
                assert!($bits::get_ovector_pointer(ptr::null_mut()).is_null());
                assert_eq!($bits::get_startchar(ptr::null()), 0);
                assert_eq!($bits::get_match_data_heapframes_size(ptr::null()), 0);
                assert_eq!($bits::next_match(ptr::null_mut(), &mut start, &mut options), 0);
            }
            assert_eq!((start, options), (7, 7));
        })*};
    }
    check!(bits8 bits16 bits32);
}
