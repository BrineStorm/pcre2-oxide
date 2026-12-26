//! The exported functions. The original builds one library for each width
//! of code units and adds the width to each name, as in `pcre2_compile_8`.
//! This library has all three sets. Each function here passes its
//! arguments on to the implementation for its width.
//!
//! Each function has the arguments and the results of the function of the
//! original with the same name, which the manual page of PCRE2 with that
//! name describes in full. The documentation here says what each one does.

/// Defines the functions of one width in the module that calls it.
macro_rules! exports {
    ($U:ty, $w:literal) => {
        use std::ffi::{c_int, c_void};

        use crate::caller::{copy_caller_object, free_caller_object};
        use crate::compile::{CodeBlock, EnumerateFn};
        use crate::context::{
            self, get, set, CompileContext, ConvertContext, GeneralContext, GuardFn, MatchContext,
        };
        use crate::match_data::{self, MatchDataBlock};
        use crate::matcher::{self, CalloutFnC};
        use crate::memctl::{self, FreeFn, MallocFn};
        use crate::substitute::{self, CaseCalloutFnC, SubstituteCalloutFnC};
        use crate::{compile, convert, misc, serialize, substring};
        use pcre2_oxide::raw::PCRE2_ERROR_NULL;

        type U = $U;

        /// Gives the value of a build option of the library, or the size of the buffer it needs.
        #[export_name = concat!("pcre2_config_", $w)]
        pub unsafe extern "C" fn config(what: u32, field: *mut c_void) -> c_int {
            unsafe { misc::config::<U>(what, field) }
        }

        // General contexts.

        /// Creates a general context with the memory functions of the caller.
        #[export_name = concat!("pcre2_general_context_create_", $w)]
        pub extern "C" fn general_context_create(
            malloc: Option<MallocFn>,
            free: Option<FreeFn>,
            data: *mut c_void,
        ) -> *mut GeneralContext {
            context::general_context_create(malloc, free, data)
        }

        /// Copies a general context.
        #[export_name = concat!("pcre2_general_context_copy_", $w)]
        pub unsafe extern "C" fn general_context_copy(
            gcontext: *const GeneralContext,
        ) -> *mut GeneralContext {
            unsafe { copy_caller_object(gcontext) }
        }

        /// Frees a general context. A null pointer does nothing.
        #[export_name = concat!("pcre2_general_context_free_", $w)]
        pub unsafe extern "C" fn general_context_free(gcontext: *mut GeneralContext) {
            unsafe { free_caller_object(gcontext) }
        }

        // Compile contexts.

        /// Creates a compile context with the default settings.
        #[export_name = concat!("pcre2_compile_context_create_", $w)]
        pub unsafe extern "C" fn compile_context_create(
            gcontext: *const GeneralContext,
        ) -> *mut CompileContext {
            unsafe { context::compile_context_create(gcontext) }
        }

        /// Copies a compile context.
        #[export_name = concat!("pcre2_compile_context_copy_", $w)]
        pub unsafe extern "C" fn compile_context_copy(
            ccontext: *const CompileContext,
        ) -> *mut CompileContext {
            unsafe { copy_caller_object(ccontext) }
        }

        /// Frees a compile context. A null pointer does nothing.
        #[export_name = concat!("pcre2_compile_context_free_", $w)]
        pub unsafe extern "C" fn compile_context_free(ccontext: *mut CompileContext) {
            unsafe { free_caller_object(ccontext) }
        }

        /// Sets which characters `\R` matches in a compile context.
        #[export_name = concat!("pcre2_set_bsr_", $w)]
        pub unsafe extern "C" fn set_bsr(ccontext: *mut CompileContext, value: u32) -> c_int {
            unsafe { set(ccontext, |c| c.set(|c| c.set_bsr(value))) }
        }

        /// Sets the character tables of a compile context.
        #[export_name = concat!("pcre2_set_character_tables_", $w)]
        pub unsafe extern "C" fn set_character_tables(
            ccontext: *mut CompileContext,
            tables: *const u8,
        ) -> c_int {
            unsafe { context::set_character_tables(ccontext, tables) }
        }

        /// Sets the extra options of a compile context.
        #[export_name = concat!("pcre2_set_compile_extra_options_", $w)]
        pub unsafe extern "C" fn set_compile_extra_options(
            ccontext: *mut CompileContext,
            options: u32,
        ) -> c_int {
            unsafe {
                set(ccontext, |c| {
                    c.set(|c| c.set_compile_extra_options(options))
                })
            }
        }

        /// Sets the longest pattern, in code units, that a compile context accepts.
        #[export_name = concat!("pcre2_set_max_pattern_length_", $w)]
        pub unsafe extern "C" fn set_max_pattern_length(
            ccontext: *mut CompileContext,
            length: usize,
        ) -> c_int {
            unsafe { set(ccontext, |c| c.set(|c| c.set_max_pattern_length(length))) }
        }

        /// Sets the largest compiled pattern, in bytes, that a compile context accepts.
        #[export_name = concat!("pcre2_set_max_pattern_compiled_length_", $w)]
        pub unsafe extern "C" fn set_max_pattern_compiled_length(
            ccontext: *mut CompileContext,
            length: usize,
        ) -> c_int {
            unsafe {
                set(ccontext, |c| {
                    c.set(|c| c.set_max_pattern_compiled_length(length))
                })
            }
        }

        /// Sets the longest variable-length lookbehind that a compile context accepts.
        #[export_name = concat!("pcre2_set_max_varlookbehind_", $w)]
        pub unsafe extern "C" fn set_max_varlookbehind(
            ccontext: *mut CompileContext,
            limit: u32,
        ) -> c_int {
            unsafe { set(ccontext, |c| c.set(|c| c.set_max_varlookbehind(limit))) }
        }

        /// Sets the newline convention of a compile context.
        #[export_name = concat!("pcre2_set_newline_", $w)]
        pub unsafe extern "C" fn set_newline(ccontext: *mut CompileContext, newline: u32) -> c_int {
            unsafe { set(ccontext, |c| c.set(|c| c.set_newline(newline))) }
        }

        /// Sets the deepest nesting of parentheses that a compile context accepts.
        #[export_name = concat!("pcre2_set_parens_nest_limit_", $w)]
        pub unsafe extern "C" fn set_parens_nest_limit(
            ccontext: *mut CompileContext,
            limit: u32,
        ) -> c_int {
            unsafe { set(ccontext, |c| c.set(|c| c.set_parens_nest_limit(limit))) }
        }

        /// Sets a function that compiling calls at each nested group and that may stop it.
        #[export_name = concat!("pcre2_set_compile_recursion_guard_", $w)]
        pub unsafe extern "C" fn set_compile_recursion_guard(
            ccontext: *mut CompileContext,
            guard: Option<GuardFn>,
            data: *mut c_void,
        ) -> c_int {
            unsafe { context::set_compile_recursion_guard(ccontext, guard, data) }
        }

        /// Turns an optimization of compiling on or off in a compile context.
        #[export_name = concat!("pcre2_set_optimize_", $w)]
        pub unsafe extern "C" fn set_optimize(
            ccontext: *mut CompileContext,
            directive: u32,
        ) -> c_int {
            unsafe { set(ccontext, |c| c.set(|c| c.set_optimize(directive))) }
        }

        /// Gives which characters `\R` matches in a compile context.
        #[export_name = concat!("pcre2_get_bsr_", $w)]
        pub unsafe extern "C" fn get_bsr(
            ccontext: *const CompileContext,
            value: *mut u32,
        ) -> c_int {
            unsafe { get(ccontext, value, |c| u32::from(c.bsr_convention)) }
        }

        /// Gives the greatest length of a pattern in a compile context.
        #[export_name = concat!("pcre2_get_max_pattern_length_", $w)]
        pub unsafe extern "C" fn get_max_pattern_length(
            ccontext: *const CompileContext,
            length: *mut usize,
        ) -> c_int {
            unsafe { get(ccontext, length, |c| c.max_pattern_length) }
        }

        /// Gives the newline convention of a compile context.
        #[export_name = concat!("pcre2_get_newline_", $w)]
        pub unsafe extern "C" fn get_newline(
            ccontext: *const CompileContext,
            newline: *mut u32,
        ) -> c_int {
            unsafe { get(ccontext, newline, |c| u32::from(c.newline_convention)) }
        }

        /// Gives the limit on nested parentheses of a compile context.
        #[export_name = concat!("pcre2_get_parens_nest_limit_", $w)]
        pub unsafe extern "C" fn get_parens_nest_limit(
            ccontext: *const CompileContext,
            limit: *mut u32,
        ) -> c_int {
            unsafe { get(ccontext, limit, |c| c.parens_nest_limit) }
        }

        // Match contexts.

        /// Creates a match context with the default settings.
        #[export_name = concat!("pcre2_match_context_create_", $w)]
        pub unsafe extern "C" fn match_context_create(
            gcontext: *const GeneralContext,
        ) -> *mut MatchContext<U> {
            unsafe { context::match_context_create(gcontext) }
        }

        /// Copies a match context.
        #[export_name = concat!("pcre2_match_context_copy_", $w)]
        pub unsafe extern "C" fn match_context_copy(
            mcontext: *const MatchContext<U>,
        ) -> *mut MatchContext<U> {
            unsafe { copy_caller_object(mcontext) }
        }

        /// Frees a match context. A null pointer does nothing.
        #[export_name = concat!("pcre2_match_context_free_", $w)]
        pub unsafe extern "C" fn match_context_free(mcontext: *mut MatchContext<U>) {
            unsafe { free_caller_object(mcontext) }
        }

        /// Sets the depth limit of backtracking in a match context.
        #[export_name = concat!("pcre2_set_depth_limit_", $w)]
        pub unsafe extern "C" fn set_depth_limit(
            mcontext: *mut MatchContext<U>,
            limit: u32,
        ) -> c_int {
            unsafe { set(mcontext, |c| c.set(|c| c.set_depth_limit(limit))) }
        }

        /// Sets the heap limit of backtracking, in kibibytes, in a match context.
        #[export_name = concat!("pcre2_set_heap_limit_", $w)]
        pub unsafe extern "C" fn set_heap_limit(
            mcontext: *mut MatchContext<U>,
            limit: u32,
        ) -> c_int {
            unsafe { set(mcontext, |c| c.set(|c| c.set_heap_limit(limit))) }
        }

        /// Sets the match limit in a match context.
        #[export_name = concat!("pcre2_set_match_limit_", $w)]
        pub unsafe extern "C" fn set_match_limit(
            mcontext: *mut MatchContext<U>,
            limit: u32,
        ) -> c_int {
            unsafe { set(mcontext, |c| c.set(|c| c.set_match_limit(limit))) }
        }

        /// Sets the offset in the subject past which no match may start.
        #[export_name = concat!("pcre2_set_offset_limit_", $w)]
        pub unsafe extern "C" fn set_offset_limit(
            mcontext: *mut MatchContext<U>,
            limit: usize,
        ) -> c_int {
            unsafe { set(mcontext, |c| c.set(|c| c.set_offset_limit(limit))) }
        }

        /// Gives the depth limit of backtracking of a match context.
        #[export_name = concat!("pcre2_get_depth_limit_", $w)]
        pub unsafe extern "C" fn get_depth_limit(
            mcontext: *const MatchContext<U>,
            limit: *mut u32,
        ) -> c_int {
            unsafe { get(mcontext, limit, |c| c.depth_limit) }
        }

        /// Gives the heap limit of backtracking, in kibibytes, of a match context.
        #[export_name = concat!("pcre2_get_heap_limit_", $w)]
        pub unsafe extern "C" fn get_heap_limit(
            mcontext: *const MatchContext<U>,
            limit: *mut u32,
        ) -> c_int {
            unsafe { get(mcontext, limit, |c| c.heap_limit) }
        }

        /// Gives the limit on calls of the match function of a match context.
        #[export_name = concat!("pcre2_get_match_limit_", $w)]
        pub unsafe extern "C" fn get_match_limit(
            mcontext: *const MatchContext<U>,
            limit: *mut u32,
        ) -> c_int {
            unsafe { get(mcontext, limit, |c| c.match_limit) }
        }

        /// Gives the offset past which no match may start of a match context.
        #[export_name = concat!("pcre2_get_offset_limit_", $w)]
        pub unsafe extern "C" fn get_offset_limit(
            mcontext: *const MatchContext<U>,
            limit: *mut usize,
        ) -> c_int {
            unsafe { get(mcontext, limit, |c| c.offset_limit) }
        }

        /// The old name of `pcre2_set_depth_limit()`.
        #[export_name = concat!("pcre2_set_recursion_limit_", $w)]
        pub unsafe extern "C" fn set_recursion_limit(
            mcontext: *mut MatchContext<U>,
            limit: u32,
        ) -> c_int {
            unsafe { set(mcontext, |c| c.set(|c| c.set_recursion_limit(limit))) }
        }

        /// Obsolete in the original, which ignores it.
        /// Does nothing, as in the original since release 10.30.
        #[export_name = concat!("pcre2_set_recursion_memory_management_", $w)]
        pub extern "C" fn set_recursion_memory_management(
            _mcontext: *mut MatchContext<U>,
            _malloc: Option<MallocFn>,
            _free: Option<FreeFn>,
            _data: *mut c_void,
        ) -> c_int {
            0
        }

        // Convert contexts.

        /// Creates a context for pattern conversion.
        #[export_name = concat!("pcre2_convert_context_create_", $w)]
        pub unsafe extern "C" fn convert_context_create(
            gcontext: *const GeneralContext,
        ) -> *mut ConvertContext {
            unsafe { context::convert_context_create(gcontext) }
        }

        /// Copies a context for pattern conversion.
        #[export_name = concat!("pcre2_convert_context_copy_", $w)]
        pub unsafe extern "C" fn convert_context_copy(
            cvcontext: *const ConvertContext,
        ) -> *mut ConvertContext {
            unsafe { copy_caller_object(cvcontext) }
        }

        /// Frees a context for pattern conversion. A null pointer does nothing.
        #[export_name = concat!("pcre2_convert_context_free_", $w)]
        pub unsafe extern "C" fn convert_context_free(cvcontext: *mut ConvertContext) {
            unsafe { free_caller_object(cvcontext) }
        }

        /// Sets the escape character of glob patterns in a convert context.
        #[export_name = concat!("pcre2_set_glob_escape_", $w)]
        pub unsafe extern "C" fn set_glob_escape(
            cvcontext: *mut ConvertContext,
            escape: u32,
        ) -> c_int {
            unsafe { set(cvcontext, |c| c.set(|c| c.set_glob_escape(escape))) }
        }

        /// Sets the path separator of glob patterns in a convert context.
        #[export_name = concat!("pcre2_set_glob_separator_", $w)]
        pub unsafe extern "C" fn set_glob_separator(
            cvcontext: *mut ConvertContext,
            separator: u32,
        ) -> c_int {
            unsafe { set(cvcontext, |c| c.set(|c| c.set_glob_separator(separator))) }
        }

        // Compiled patterns.

        /// Compiles a pattern, or gives the error number and its offset.
        #[export_name = concat!("pcre2_compile_", $w)]
        pub unsafe extern "C" fn compile(
            pattern: *const U,
            length: usize,
            options: u32,
            errorcode: *mut c_int,
            erroroffset: *mut usize,
            ccontext: *const CompileContext,
        ) -> *mut CodeBlock<U> {
            unsafe {
                compile::compile_pattern(pattern, length, options, errorcode, erroroffset, ccontext)
            }
        }

        /// Frees a compiled pattern. A null pointer does nothing.
        #[export_name = concat!("pcre2_code_free_", $w)]
        pub unsafe extern "C" fn code_free(code: *mut CodeBlock<U>) {
            unsafe { compile::code_free(code) }
        }

        /// Copies a compiled pattern, which shares the character tables of the copied one.
        #[export_name = concat!("pcre2_code_copy_", $w)]
        pub unsafe extern "C" fn code_copy(code: *const CodeBlock<U>) -> *mut CodeBlock<U> {
            unsafe { compile::code_copy(code, false) }
        }

        /// Copies a compiled pattern with its own copy of the character tables.
        #[export_name = concat!("pcre2_code_copy_with_tables_", $w)]
        pub unsafe extern "C" fn code_copy_with_tables(
            code: *const CodeBlock<U>,
        ) -> *mut CodeBlock<U> {
            unsafe { compile::code_copy(code, true) }
        }

        /// Gives a piece of information about a compiled pattern.
        #[export_name = concat!("pcre2_pattern_info_", $w)]
        pub unsafe extern "C" fn pattern_info(
            code: *const CodeBlock<U>,
            what: u32,
            field: *mut c_void,
        ) -> c_int {
            unsafe { compile::info(code, what, field) }
        }

        /// Calls a function for each callout of a compiled pattern.
        #[export_name = concat!("pcre2_callout_enumerate_", $w)]
        pub unsafe extern "C" fn callout_enumerate(
            code: *const CodeBlock<U>,
            callback: Option<EnumerateFn<U>>,
            data: *mut c_void,
        ) -> c_int {
            unsafe { compile::enumerate(code, callback, data) }
        }

        // Matching.

        /// Sets the callout function of a match context.
        #[export_name = concat!("pcre2_set_callout_", $w)]
        pub unsafe extern "C" fn set_callout(
            mcontext: *mut MatchContext<U>,
            callout: Option<CalloutFnC<U>>,
            data: *mut c_void,
        ) -> c_int {
            unsafe { matcher::set_callout(mcontext, callout, data) }
        }

        /// Creates a match data block for a number of pairs of offsets.
        #[export_name = concat!("pcre2_match_data_create_", $w)]
        pub unsafe extern "C" fn match_data_create(
            oveccount: u32,
            gcontext: *const GeneralContext,
        ) -> *mut MatchDataBlock<U> {
            unsafe { match_data::create(oveccount, gcontext) }
        }

        /// Creates a match data block with room for the groups of a pattern.
        #[export_name = concat!("pcre2_match_data_create_from_pattern_", $w)]
        pub unsafe extern "C" fn match_data_create_from_pattern(
            code: *const CodeBlock<U>,
            gcontext: *const GeneralContext,
        ) -> *mut MatchDataBlock<U> {
            unsafe { match_data::create_from_pattern(code, gcontext) }
        }

        /// Frees a match data block. A null pointer does nothing.
        #[export_name = concat!("pcre2_match_data_free_", $w)]
        pub unsafe extern "C" fn match_data_free(match_data: *mut MatchDataBlock<U>) {
            unsafe { match_data::free(match_data) }
        }

        /// Matches a compiled pattern against a subject with the backtracking matcher.
        #[export_name = concat!("pcre2_match_", $w)]
        pub unsafe extern "C" fn match_(
            code: *const CodeBlock<U>,
            subject: *const U,
            length: usize,
            start_offset: usize,
            options: u32,
            match_data: *mut MatchDataBlock<U>,
            mcontext: *const MatchContext<U>,
        ) -> c_int {
            unsafe {
                matcher::match_(
                    code,
                    subject,
                    length,
                    start_offset,
                    options,
                    match_data,
                    mcontext,
                )
            }
        }

        /// Matches a compiled pattern against a subject with the DFA matcher.
        #[export_name = concat!("pcre2_dfa_match_", $w)]
        pub unsafe extern "C" fn dfa_match(
            code: *const CodeBlock<U>,
            subject: *const U,
            length: usize,
            start_offset: usize,
            options: u32,
            match_data: *mut MatchDataBlock<U>,
            mcontext: *const MatchContext<U>,
            workspace: *mut c_int,
            wscount: usize,
        ) -> c_int {
            unsafe {
                matcher::dfa_match_(
                    code,
                    subject,
                    length,
                    start_offset,
                    options,
                    match_data,
                    mcontext,
                    workspace,
                    wscount,
                )
            }
        }

        /// Fails with the error of a pattern without JIT code, as this library has no JIT.
        #[export_name = concat!("pcre2_jit_match_", $w)]
        pub unsafe extern "C" fn jit_match(
            _code: *const CodeBlock<U>,
            _subject: *const U,
            _length: usize,
            _start_offset: usize,
            _options: u32,
            match_data: *mut MatchDataBlock<U>,
            _mcontext: *const MatchContext<U>,
        ) -> c_int {
            match unsafe { match_data.as_mut() } {
                Some(match_data) => matcher::jit_match(match_data),
                None => PCRE2_ERROR_NULL,
            }
        }

        /// Gives the last mark name of a match, or a null pointer.
        #[export_name = concat!("pcre2_get_mark_", $w)]
        pub unsafe extern "C" fn get_mark(match_data: *const MatchDataBlock<U>) -> *const U {
            match unsafe { match_data.as_ref() } {
                Some(block) => match_data::mark(block),
                None => std::ptr::null(),
            }
        }

        /// Gives the size of a match data block in bytes.
        #[export_name = concat!("pcre2_get_match_data_size_", $w)]
        pub unsafe extern "C" fn get_match_data_size(
            match_data: *const MatchDataBlock<U>,
        ) -> usize {
            unsafe { match_data.as_ref() }.map_or(0, match_data::size)
        }

        /// Gives the size of the backtracking frames that a match data block keeps.
        #[export_name = concat!("pcre2_get_match_data_heapframes_size_", $w)]
        pub unsafe extern "C" fn get_match_data_heapframes_size(
            match_data: *const MatchDataBlock<U>,
        ) -> usize {
            unsafe { match_data.as_ref() }.map_or(0, |block| block.heapframes_size)
        }

        /// Gives the number of pairs of offsets in a match data block.
        #[export_name = concat!("pcre2_get_ovector_count_", $w)]
        pub unsafe extern "C" fn get_ovector_count(match_data: *const MatchDataBlock<U>) -> u32 {
            unsafe { match_data.as_ref() }.map_or(0, |block| u32::from(block.oveccount))
        }

        /// Gives a pointer to the offsets of a match data block.
        #[export_name = concat!("pcre2_get_ovector_pointer_", $w)]
        pub unsafe extern "C" fn get_ovector_pointer(
            match_data: *mut MatchDataBlock<U>,
        ) -> *mut usize {
            if match_data.is_null() {
                return std::ptr::null_mut();
            }
            unsafe { MatchDataBlock::ovector(match_data) }
        }

        /// Gives the offset where the last match started, before any `\K`.
        #[export_name = concat!("pcre2_get_startchar_", $w)]
        pub unsafe extern "C" fn get_startchar(match_data: *const MatchDataBlock<U>) -> usize {
            unsafe { match_data.as_ref() }.map_or(0, |block| block.startchar)
        }

        /// Gives the subject of the last match, or its copy, and puts its
        /// length where `length` points unless that is null.
        #[export_name = concat!("pcre2_get_subject_", $w)]
        pub unsafe extern "C" fn get_subject(
            match_data: *const MatchDataBlock<U>,
            length: *mut usize,
        ) -> *const U {
            let Some(block) = (unsafe { match_data.as_ref() }) else {
                return std::ptr::null();
            };
            let (subject, subject_length) = match_data::subject(block);
            if let Some(length) = unsafe { length.as_mut() } {
                *length = subject_length;
            }
            subject
        }

        /// Gives the options and the offset for the next match of a global search.
        #[export_name = concat!("pcre2_next_match_", $w)]
        pub unsafe extern "C" fn next_match(
            match_data: *const MatchDataBlock<U>,
            start_offset: *mut usize,
            options: *mut u32,
        ) -> c_int {
            if match_data.is_null() {
                return 0;
            }
            unsafe { match_data::next(match_data, start_offset, options) }
        }

        // Captured strings.

        /// Copies a captured group, found by name, into a buffer.
        #[export_name = concat!("pcre2_substring_copy_byname_", $w)]
        pub unsafe extern "C" fn substring_copy_byname(
            match_data: *const MatchDataBlock<U>,
            name: *const U,
            buffer: *mut U,
            sizeptr: *mut usize,
        ) -> c_int {
            unsafe { substring::copy(match_data, None, name, buffer, sizeptr) }
        }

        /// Copies a captured group, found by number, into a buffer.
        #[export_name = concat!("pcre2_substring_copy_bynumber_", $w)]
        pub unsafe extern "C" fn substring_copy_bynumber(
            match_data: *const MatchDataBlock<U>,
            number: u32,
            buffer: *mut U,
            sizeptr: *mut usize,
        ) -> c_int {
            unsafe { substring::copy(match_data, Some(number), std::ptr::null(), buffer, sizeptr) }
        }

        /// Frees a group that `pcre2_substring_get_byname()` or `pcre2_substring_get_bynumber()` gave.
        #[export_name = concat!("pcre2_substring_free_", $w)]
        pub unsafe extern "C" fn substring_free(string: *mut U) {
            unsafe { memctl::free_with_memctl(string.cast()) }
        }

        /// Copies a captured group, found by name, into new memory.
        #[export_name = concat!("pcre2_substring_get_byname_", $w)]
        pub unsafe extern "C" fn substring_get_byname(
            match_data: *const MatchDataBlock<U>,
            name: *const U,
            stringptr: *mut *mut U,
            sizeptr: *mut usize,
        ) -> c_int {
            unsafe { substring::get(match_data, None, name, stringptr, sizeptr) }
        }

        /// Copies a captured group, found by number, into new memory.
        #[export_name = concat!("pcre2_substring_get_bynumber_", $w)]
        pub unsafe extern "C" fn substring_get_bynumber(
            match_data: *const MatchDataBlock<U>,
            number: u32,
            stringptr: *mut *mut U,
            sizeptr: *mut usize,
        ) -> c_int {
            unsafe {
                substring::get(
                    match_data,
                    Some(number),
                    std::ptr::null(),
                    stringptr,
                    sizeptr,
                )
            }
        }

        /// Gives the length of a captured group, found by name.
        #[export_name = concat!("pcre2_substring_length_byname_", $w)]
        pub unsafe extern "C" fn substring_length_byname(
            match_data: *const MatchDataBlock<U>,
            name: *const U,
            sizeptr: *mut usize,
        ) -> c_int {
            unsafe { substring::length(match_data, None, name, sizeptr) }
        }

        /// Gives the length of a captured group, found by number.
        #[export_name = concat!("pcre2_substring_length_bynumber_", $w)]
        pub unsafe extern "C" fn substring_length_bynumber(
            match_data: *const MatchDataBlock<U>,
            number: u32,
            sizeptr: *mut usize,
        ) -> c_int {
            unsafe { substring::length(match_data, Some(number), std::ptr::null(), sizeptr) }
        }

        /// Finds the first and the last entry of a name in the table of names of a pattern.
        #[export_name = concat!("pcre2_substring_nametable_scan_", $w)]
        pub unsafe extern "C" fn substring_nametable_scan(
            code: *const CodeBlock<U>,
            name: *const U,
            firstptr: *mut *const U,
            lastptr: *mut *const U,
        ) -> c_int {
            unsafe { substring::nametable_scan(code, name, firstptr, lastptr) }
        }

        /// Gives the number of a named group.
        #[export_name = concat!("pcre2_substring_number_from_name_", $w)]
        pub unsafe extern "C" fn substring_number_from_name(
            code: *const CodeBlock<U>,
            name: *const U,
        ) -> c_int {
            unsafe { substring::number_from_name(code, name) }
        }

        /// Frees a list that `pcre2_substring_list_get()` gave.
        #[export_name = concat!("pcre2_substring_list_free_", $w)]
        pub unsafe extern "C" fn substring_list_free(list: *mut *mut U) {
            unsafe { memctl::free_with_memctl(list.cast()) }
        }

        /// Copies every captured group of a match into new memory.
        #[export_name = concat!("pcre2_substring_list_get_", $w)]
        pub unsafe extern "C" fn substring_list_get(
            match_data: *const MatchDataBlock<U>,
            listptr: *mut *mut *mut U,
            lengthsptr: *mut *mut usize,
        ) -> c_int {
            unsafe { substring::list_get(match_data, listptr, lengthsptr) }
        }

        // Substitution.

        /// Matches a pattern and replaces the match, or every match, in a copy of the subject.
        #[export_name = concat!("pcre2_substitute_", $w)]
        pub unsafe extern "C" fn substitute(
            code: *const CodeBlock<U>,
            subject: *const U,
            length: usize,
            start_offset: usize,
            options: u32,
            match_data: *mut MatchDataBlock<U>,
            mcontext: *const MatchContext<U>,
            replacement: *const U,
            rlength: usize,
            buffer: *mut U,
            blength: *mut usize,
        ) -> c_int {
            unsafe {
                substitute::substitute_(
                    code,
                    subject,
                    length,
                    start_offset,
                    options,
                    match_data,
                    mcontext,
                    replacement,
                    rlength,
                    buffer,
                    blength,
                )
            }
        }

        /// Sets the function that substitution calls after each replacement.
        #[export_name = concat!("pcre2_set_substitute_callout_", $w)]
        pub unsafe extern "C" fn set_substitute_callout(
            mcontext: *mut MatchContext<U>,
            callout: Option<SubstituteCalloutFnC<U>>,
            data: *mut c_void,
        ) -> c_int {
            unsafe { substitute::set_substitute_callout(mcontext, callout, data) }
        }

        /// Sets the function that changes the case of replaced text.
        #[export_name = concat!("pcre2_set_substitute_case_callout_", $w)]
        pub unsafe extern "C" fn set_substitute_case_callout(
            mcontext: *mut MatchContext<U>,
            callout: Option<CaseCalloutFnC<U>>,
            data: *mut c_void,
        ) -> c_int {
            unsafe { substitute::set_substitute_case_callout(mcontext, callout, data) }
        }

        // Serialization.

        /// Writes a list of compiled patterns into a block of bytes.
        #[export_name = concat!("pcre2_serialize_encode_", $w)]
        pub unsafe extern "C" fn serialize_encode(
            codes: *const *const CodeBlock<U>,
            number_of_codes: i32,
            serialized_bytes: *mut *mut u8,
            serialized_size: *mut usize,
            gcontext: *const GeneralContext,
        ) -> i32 {
            unsafe {
                serialize::encode(
                    codes,
                    number_of_codes,
                    serialized_bytes,
                    serialized_size,
                    gcontext,
                )
            }
        }

        /// Reads compiled patterns back from a block of bytes, after a check of the data.
        #[export_name = concat!("pcre2_serialize_decode_", $w)]
        pub unsafe extern "C" fn serialize_decode(
            codes: *mut *mut CodeBlock<U>,
            number_of_codes: i32,
            bytes: *const u8,
            gcontext: *const GeneralContext,
        ) -> i32 {
            unsafe { serialize::decode(codes, number_of_codes, bytes, gcontext) }
        }

        /// Gives the number of patterns in a block of serialized bytes.
        #[export_name = concat!("pcre2_serialize_get_number_of_codes_", $w)]
        pub unsafe extern "C" fn serialize_get_number_of_codes(bytes: *const u8) -> i32 {
            unsafe { serialize::number_of_codes::<U>(bytes) }
        }

        /// Frees a block that `pcre2_serialize_encode()` gave. A null pointer does nothing.
        #[export_name = concat!("pcre2_serialize_free_", $w)]
        pub unsafe extern "C" fn serialize_free(bytes: *mut u8) {
            unsafe { memctl::free_with_memctl(bytes) }
        }

        // Pattern conversion.

        /// Converts a glob or a POSIX pattern into a pattern of PCRE2.
        #[export_name = concat!("pcre2_pattern_convert_", $w)]
        pub unsafe extern "C" fn pattern_convert(
            pattern: *const U,
            length: usize,
            options: u32,
            buffptr: *mut *mut U,
            bufflenptr: *mut usize,
            cvcontext: *const ConvertContext,
        ) -> c_int {
            unsafe { convert::convert(pattern, length, options, buffptr, bufflenptr, cvcontext) }
        }

        /// Frees a pattern that `pcre2_pattern_convert()` gave. A null pointer does nothing.
        #[export_name = concat!("pcre2_converted_pattern_free_", $w)]
        pub unsafe extern "C" fn converted_pattern_free(converted: *mut U) {
            unsafe { memctl::free_with_memctl(converted.cast()) }
        }

        // Error messages and character tables.

        /// Copies the message of an error number into a buffer.
        #[export_name = concat!("pcre2_get_error_message_", $w)]
        pub unsafe extern "C" fn get_error_message(
            enumber: c_int,
            buffer: *mut U,
            size: usize,
        ) -> c_int {
            unsafe { misc::error_message(enumber, buffer, size) }
        }

        /// Builds character tables for the current locale.
        #[export_name = concat!("pcre2_maketables_", $w)]
        pub unsafe extern "C" fn maketables(gcontext: *const GeneralContext) -> *const u8 {
            unsafe { misc::make_tables(gcontext) }
        }

        /// Frees character tables that `pcre2_maketables()` built.
        #[export_name = concat!("pcre2_maketables_free_", $w)]
        pub unsafe extern "C" fn maketables_free(
            gcontext: *const GeneralContext,
            tables: *const u8,
        ) {
            unsafe { misc::free_tables(gcontext, tables) }
        }

        // The JIT compiler, absent as in a build of the original without it.

        /// Gives the error of a library without JIT, as this library has no JIT.
        #[export_name = concat!("pcre2_jit_compile_", $w)]
        pub unsafe extern "C" fn jit_compile(code: *mut CodeBlock<U>, options: u32) -> c_int {
            unsafe { misc::jit_compile(code, options) }
        }

        /// Does nothing, as this library has no JIT.
        #[export_name = concat!("pcre2_jit_free_unused_memory_", $w)]
        pub extern "C" fn jit_free_unused_memory(_gcontext: *mut GeneralContext) {}

        /// Gives a null pointer, as this library has no JIT.
        #[export_name = concat!("pcre2_jit_stack_create_", $w)]
        pub extern "C" fn jit_stack_create(
            _startsize: usize,
            _maxsize: usize,
            _gcontext: *mut GeneralContext,
        ) -> *mut c_void {
            std::ptr::null_mut()
        }

        /// Does nothing, as this library has no JIT.
        #[export_name = concat!("pcre2_jit_stack_assign_", $w)]
        pub extern "C" fn jit_stack_assign(
            _mcontext: *mut MatchContext<U>,
            _callback: *mut c_void,
            _data: *mut c_void,
        ) {
        }

        /// Does nothing, as this library has no JIT.
        #[export_name = concat!("pcre2_jit_stack_free_", $w)]
        pub extern "C" fn jit_stack_free(_stack: *mut c_void) {}
    };
}

/// The functions of the 8-bit library.
pub mod bits8 {
    exports!(u8, "8");
}

/// The functions of the 16-bit library.
pub mod bits16 {
    exports!(u16, "16");
}

/// The functions of the 32-bit library.
pub mod bits32 {
    exports!(u32, "32");
}

/// The POSIX functions, which have no width.
pub mod posix {
    use std::ffi::{c_char, c_int};

    use pcre2_oxide::raw::posix::RegMatch;

    use crate::posix::{self, RegexT};

    /// Compiles a pattern for the POSIX interface of `pcre2posix.h`.
    #[export_name = "pcre2_regcomp"]
    pub unsafe extern "C" fn regcomp(
        preg: *mut RegexT,
        pattern: *const c_char,
        cflags: c_int,
    ) -> c_int {
        unsafe { posix::comp(preg, pattern, cflags) }
    }

    /// Matches a pattern of the POSIX interface against a string.
    #[export_name = "pcre2_regexec"]
    pub unsafe extern "C" fn regexec(
        preg: *const RegexT,
        string: *const c_char,
        nmatch: usize,
        pmatch: *mut RegMatch,
        eflags: c_int,
    ) -> c_int {
        unsafe { posix::exec(preg, string, nmatch, pmatch, eflags) }
    }

    /// Copies the message of a POSIX error into a buffer.
    #[export_name = "pcre2_regerror"]
    pub unsafe extern "C" fn regerror(
        errcode: c_int,
        preg: *const RegexT,
        errbuf: *mut c_char,
        errbuf_size: usize,
    ) -> usize {
        unsafe { posix::error(errcode, preg, errbuf, errbuf_size) }
    }

    /// Frees the memory of a POSIX pattern.
    #[export_name = "pcre2_regfree"]
    pub unsafe extern "C" fn regfree(preg: *mut RegexT) {
        unsafe { posix::free(preg) }
    }
}
