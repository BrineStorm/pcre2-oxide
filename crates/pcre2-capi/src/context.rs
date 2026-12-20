//! The contexts of the interface. After pcre2_context.c.
//!
//! Each context is one block of the memory functions of the general context
//! it was made with, in the layout of the original, which starts with those
//! functions. Copies of it use them too. A call makes the context of the
//! library from the fields of the context of the caller.

use std::ffi::{c_int, c_void};
use std::marker::PhantomData;

use pcre2_oxide::raw::{
    CalloutBlock, CalloutFn, CaseCalloutFn, CaseText, CodeUnit, LiveContext, MatchSettings,
    SubstituteCalloutBlock, SubstituteCalloutFn, PCRE2_ERROR_NULL,
};

use crate::matcher::{callout_of, CalloutFnC};
use crate::substitute::{
    case_callout_of, substitute_callout_of, CaseCalloutFnC, SubstituteCalloutFnC,
};

use crate::caller::{new_caller_object, CallerObject};
use crate::libc;
use crate::memctl::{FreeFn, MallocFn, Memctl};

/// `pcre2_general_context`, the memory functions of the caller.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct GeneralContext {
    pub memctl: Memctl,
}

// SAFETY: the context starts with its functions.
unsafe impl CallerObject for GeneralContext {}

/// `pcre2_compile_context`, in the layout of the original.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct CompileContext {
    pub memctl: Memctl,
    pub stack_guard: Option<GuardFn>,
    pub stack_guard_data: *mut c_void,
    /// The character tables of the caller, which the original keeps as a
    /// pointer and reads when it compiles. Null for the default tables.
    pub tables: *const u8,
    pub max_pattern_length: usize,
    pub max_pattern_compiled_length: usize,
    pub bsr_convention: u16,
    pub newline_convention: u16,
    pub parens_nest_limit: u32,
    pub extra_options: u32,
    pub max_varlookbehind: u32,
    pub optimization_flags: u32,
}

// SAFETY: the context starts with its functions.
unsafe impl CallerObject for CompileContext {}

impl CompileContext {
    /// A context with the settings of a context of the library.
    fn from_core(memctl: Memctl, core: &pcre2_oxide::raw::CompileContext) -> Self {
        CompileContext {
            memctl,
            stack_guard: None,
            stack_guard_data: std::ptr::null_mut(),
            tables: std::ptr::null(),
            max_pattern_length: core.max_pattern_length(),
            max_pattern_compiled_length: core.max_pattern_compiled_length(),
            bsr_convention: core.bsr() as u16,
            newline_convention: core.newline() as u16,
            parens_nest_limit: core.parens_nest_limit(),
            extra_options: core.compile_extra_options(),
            max_varlookbehind: core.max_varlookbehind(),
            optimization_flags: core.optimization_flags(),
        }
    }

    /// The context of the library with the numbers of this one. The
    /// compiler gets the tables and the guard of the caller apart from it.
    pub fn numbers(&self) -> pcre2_oxide::raw::CompileContext {
        let mut core = pcre2_oxide::raw::CompileContext::new();
        core.set_max_pattern_length(self.max_pattern_length);
        core.set_max_pattern_compiled_length(self.max_pattern_compiled_length);
        core.set_bsr(u32::from(self.bsr_convention));
        core.set_newline(u32::from(self.newline_convention));
        core.set_parens_nest_limit(self.parens_nest_limit);
        core.set_compile_extra_options(self.extra_options);
        core.set_max_varlookbehind(self.max_varlookbehind);
        core.set_optimization_flags(self.optimization_flags);
        core
    }

    /// Runs a setter of the context of the library and keeps the numbers
    /// that it set.
    pub fn set(
        &mut self,
        setter: impl FnOnce(&mut pcre2_oxide::raw::CompileContext) -> i32,
    ) -> i32 {
        let mut core = self.numbers();
        let rc = setter(&mut core);
        *self = CompileContext {
            stack_guard: self.stack_guard,
            stack_guard_data: self.stack_guard_data,
            tables: self.tables,
            ..CompileContext::from_core(self.memctl, &core)
        };
        rc
    }

    /// The guard of the caller as a function of the library.
    pub fn guard(&self) -> Option<impl Fn(u32) -> bool + Send + Sync> {
        let guard = self.stack_guard?;
        let data = Data(self.stack_guard_data);
        Some(move |depth| {
            let data = data;
            // SAFETY: the caller of the setter promises the function.
            unsafe { guard(depth, data.0) != 0 }
        })
    }
}

/// `pcre2_match_context`, in the layout of the original. The fields of
/// JIT stay null.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct MatchContext<U: CodeUnit> {
    pub memctl: Memctl,
    jit_callback: *mut c_void,
    jit_callback_data: *mut c_void,
    pub callout: Option<CalloutFnC<U>>,
    pub callout_data: *mut c_void,
    pub substitute_callout: Option<SubstituteCalloutFnC<U>>,
    pub substitute_callout_data: *mut c_void,
    pub substitute_case_callout: Option<CaseCalloutFnC<U>>,
    pub substitute_case_callout_data: *mut c_void,
    pub offset_limit: usize,
    pub heap_limit: u32,
    pub match_limit: u32,
    pub depth_limit: u32,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    size_of::<CompileContext>() == 88
        && size_of::<MatchContext<u8>>() == 112
        && std::mem::offset_of!(MatchContext<u8>, offset_limit) == 88
        && std::mem::offset_of!(CompileContext, optimization_flags) == 80
);

// SAFETY: the context starts with its functions.
unsafe impl<U: CodeUnit> CallerObject for MatchContext<U> {}

impl<U: CodeUnit> MatchContext<U> {
    /// The context of the library with the limits of this one.
    fn numbers(&self) -> pcre2_oxide::raw::MatchContext<U> {
        let mut core = pcre2_oxide::raw::MatchContext::default();
        core.set_offset_limit(self.offset_limit);
        core.set_heap_limit(self.heap_limit);
        core.set_match_limit(self.match_limit);
        core.set_depth_limit(self.depth_limit);
        core
    }

    /// Runs a setter of the context of the library and keeps the limits
    /// that it set.
    pub fn set(
        &mut self,
        setter: impl FnOnce(&mut pcre2_oxide::raw::MatchContext<U>) -> i32,
    ) -> i32 {
        let mut core = self.numbers();
        let rc = setter(&mut core);
        self.offset_limit = core.offset_limit();
        self.heap_limit = core.heap_limit();
        self.match_limit = core.match_limit();
        self.depth_limit = core.depth_limit();
        rc
    }

    /// A copy of the context for a call, with the callouts of the caller as
    /// functions of the library. The call works with the copy as the
    /// original copies what it needs at the start, so that a callout may
    /// change or free the context. The copy lives on the stack, as the
    /// original asks the caller for no memory for it. A substitute callout
    /// gets the addresses of the subject and of the buffer.
    #[inline(always)]
    pub fn live(&self, subject: *const U, buffer: *const U) -> impl LiveContext<U> {
        let (data, substitute_data, case_data) = (
            self.callout_data,
            self.substitute_callout_data,
            self.substitute_case_callout_data,
        );
        Live {
            offset_limit: self.offset_limit,
            heap_limit: self.heap_limit,
            match_limit: self.match_limit,
            depth_limit: self.depth_limit,
            callout: self.callout.map(|f| callout_of(f, data, self.memctl)),
            substitute_callout: self
                .substitute_callout
                .map(|f| substitute_callout_of(f, substitute_data, subject, buffer)),
            case_callout: self
                .substitute_case_callout
                .map(|f| case_callout_of(f, case_data)),
            units: PhantomData,
        }
    }
}

/// A copy of a match context with its callouts, see `MatchContext::live`.
pub struct Live<U, A, B, C> {
    offset_limit: usize,
    heap_limit: u32,
    match_limit: u32,
    depth_limit: u32,
    callout: Option<A>,
    substitute_callout: Option<B>,
    case_callout: Option<C>,
    units: PhantomData<U>,
}

impl<U, A, B, C> LiveContext<U> for Live<U, A, B, C>
where
    U: CodeUnit,
    A: Fn(&CalloutBlock<U>) -> i32 + Send + Sync + 'static,
    B: Fn(&SubstituteCalloutBlock<U>) -> i32 + Send + Sync + 'static,
    C: Fn(CaseText<'_, U>, &mut [U], i32) -> usize + Send + Sync + 'static,
{
    fn settings(&self) -> MatchSettings<'_, U> {
        MatchSettings {
            offset_limit: self.offset_limit,
            heap_limit: self.heap_limit,
            match_limit: self.match_limit,
            depth_limit: self.depth_limit,
            callout: self.callout.as_ref().map(|f| f as &CalloutFn<U>),
            substitute_callout: self
                .substitute_callout
                .as_ref()
                .map(|f| f as &SubstituteCalloutFn<U>),
            substitute_case_callout: self.case_callout.as_ref().map(|f| f as &CaseCalloutFn<U>),
            ..MatchSettings::default()
        }
    }
}

/// `pcre2_convert_context`, in the layout of the original.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct ConvertContext {
    pub memctl: Memctl,
    pub glob_separator: u32,
    pub glob_escape: u32,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<GeneralContext>() == 24 && size_of::<ConvertContext>() == 32);

// SAFETY: the context starts with its functions.
unsafe impl CallerObject for ConvertContext {}

impl ConvertContext {
    /// The context of the library with the same settings.
    pub fn core(&self) -> pcre2_oxide::raw::ConvertContext {
        let mut context = pcre2_oxide::raw::ConvertContext::new();
        context.set_glob_separator(self.glob_separator);
        context.set_glob_escape(self.glob_escape);
        context
    }

    /// Runs a setter of the context of the library and keeps what it set.
    pub fn set(
        &mut self,
        setter: impl FnOnce(&mut pcre2_oxide::raw::ConvertContext) -> i32,
    ) -> i32 {
        let mut context = self.core();
        let rc = setter(&mut context);
        self.glob_separator = context.glob_separator();
        self.glob_escape = context.glob_escape();
        rc
    }
}

/// Data of the caller that goes with a function of the caller. The caller
/// is responsible for its use from other threads, as in the original.
#[derive(Clone, Copy)]
pub struct Data(pub *mut c_void);

// SAFETY: the pointer is only handed back to the functions of the caller.
unsafe impl Send for Data {}
// SAFETY: as above.
unsafe impl Sync for Data {}

/// The memory functions of a general context, or the default ones for
/// null.
///
/// # Safety
///
/// `gcontext` is null or a live general context.
pub unsafe fn memctl_from(gcontext: *const GeneralContext) -> Memctl {
    // SAFETY: the caller promises a live context.
    unsafe { gcontext.as_ref() }.map_or(Memctl::DEFAULT, |gcontext| gcontext.memctl)
}

/// Writes a setting of a context where the caller asks for it, or gives
/// `PCRE2_ERROR_NULL` when either pointer is null. The original only
/// asserts that both are there, pcre2_context.c, pcre2_get_bsr().
///
/// # Safety
///
/// `context` is null or a live context, and `value` is null or has the
/// room for a value.
pub unsafe fn get<T, V>(context: *const T, value: *mut V, getter: impl FnOnce(&T) -> V) -> c_int {
    // SAFETY: the caller promises a live context and the room.
    match unsafe { (context.as_ref(), value.as_mut()) } {
        (Some(context), Some(value)) => {
            *value = getter(context);
            0
        }
        _ => PCRE2_ERROR_NULL,
    }
}

/// Runs a setter on a context, or gives `PCRE2_ERROR_NULL` for null.
///
/// # Safety
///
/// `context` is null or a live context.
pub unsafe fn set<T>(context: *mut T, setter: impl FnOnce(&mut T) -> i32) -> c_int {
    // SAFETY: the caller promises a live context.
    unsafe { context.as_mut() }.map_or(PCRE2_ERROR_NULL, setter)
}

/// `pcre2_general_context_create()`.
pub fn general_context_create(
    malloc: Option<MallocFn>,
    free: Option<FreeFn>,
    data: *mut c_void,
) -> *mut GeneralContext {
    // A function of the caller to get memory without one to free it, or
    // the other way round, works with the function of the C library for
    // the other part, as in the original.
    let memctl = match (malloc, free) {
        (None, None) => Memctl {
            data,
            ..Memctl::DEFAULT
        },
        _ => Memctl {
            malloc: Some(malloc.unwrap_or(libc::malloc)),
            free: Some(free.unwrap_or(libc::free)),
            data,
        },
    };
    new_caller_object(&memctl, GeneralContext { memctl })
}

/// `pcre2_compile_context_create()`.
///
/// # Safety
///
/// `gcontext` is null or a live general context.
pub unsafe fn compile_context_create(gcontext: *const GeneralContext) -> *mut CompileContext {
    // SAFETY: the caller promises a live context.
    let memctl = unsafe { memctl_from(gcontext) };
    let context = CompileContext::from_core(memctl, &pcre2_oxide::raw::CompileContext::new());
    new_caller_object(&memctl, context)
}

/// `pcre2_match_context_create()`.
///
/// # Safety
///
/// `gcontext` is null or a live general context.
pub unsafe fn match_context_create<U: CodeUnit>(
    gcontext: *const GeneralContext,
) -> *mut MatchContext<U> {
    // SAFETY: the caller promises a live context.
    let memctl = unsafe { memctl_from(gcontext) };
    let defaults = pcre2_oxide::raw::MatchContext::<U>::default();
    let context = MatchContext {
        memctl,
        jit_callback: std::ptr::null_mut(),
        jit_callback_data: std::ptr::null_mut(),
        callout: None,
        callout_data: std::ptr::null_mut(),
        substitute_callout: None,
        substitute_callout_data: std::ptr::null_mut(),
        substitute_case_callout: None,
        substitute_case_callout_data: std::ptr::null_mut(),
        offset_limit: defaults.offset_limit(),
        heap_limit: defaults.heap_limit(),
        match_limit: defaults.match_limit(),
        depth_limit: defaults.depth_limit(),
    };
    new_caller_object(&memctl, context)
}

/// `pcre2_convert_context_create()`.
///
/// # Safety
///
/// `gcontext` is null or a live general context.
pub unsafe fn convert_context_create(gcontext: *const GeneralContext) -> *mut ConvertContext {
    // SAFETY: the caller promises a live context.
    let memctl = unsafe { memctl_from(gcontext) };
    let defaults = pcre2_oxide::raw::ConvertContext::new();
    let context = ConvertContext {
        memctl,
        glob_separator: defaults.glob_separator(),
        glob_escape: defaults.glob_escape(),
    };
    new_caller_object(&memctl, context)
}

/// `pcre2_set_character_tables()`. The context keeps the pointer, and so
/// does each pattern that is compiled with it, as in the original. Null
/// selects the default tables.
///
/// # Safety
///
/// `ccontext` is null or a live context, and `tables` is null or points to
/// tables of `PCRE2_CONFIG_TABLES_LENGTH` bytes, which stay alive while the
/// context compiles and while the patterns that it compiled are used.
pub unsafe fn set_character_tables(ccontext: *mut CompileContext, tables: *const u8) -> c_int {
    // SAFETY: the caller promises a live context.
    unsafe {
        set(ccontext, |context| {
            context.tables = tables;
            0
        })
    }
}

/// The function of the caller that `pcre2_set_compile_recursion_guard()`
/// sets, `int (*)(uint32_t, void *)`.
pub type GuardFn = unsafe extern "C" fn(u32, *mut c_void) -> c_int;

/// `pcre2_set_compile_recursion_guard()`. A result other than zero from
/// the function stops the compilation.
///
/// # Safety
///
/// `ccontext` is null or a live context. The function can be called with
/// `data` during each compilation with the context.
pub unsafe fn set_compile_recursion_guard(
    ccontext: *mut CompileContext,
    guard: Option<GuardFn>,
    data: *mut c_void,
) -> c_int {
    // SAFETY: the caller promises a live context.
    unsafe {
        set(ccontext, |context| {
            context.stack_guard = guard;
            context.stack_guard_data = data;
            0
        })
    }
}
