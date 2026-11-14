//! The contexts of the interface. After pcre2_context.c.
//!
//! Each context is one block of the memory functions of the general context
//! it was made with, in the layout of the original, which starts with those
//! functions. Copies of it use them too. A call makes the context of the
//! library from the fields of the context of the caller.

use std::ffi::{c_int, c_void};
use std::sync::{Arc, Mutex, Weak};

use pcre2_rs::internal::TABLES_LENGTH;
use pcre2_rs::{CodeUnit, Tables, PCRE2_ERROR_NULL};

use crate::matcher::{callout_of, CalloutFnC};
use crate::substitute::{
    case_callout_of, substitute_callout_of, CaseCalloutFnC, SubstituteCalloutFnC,
};

use crate::allocator::with_memctl;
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
    fn from_core(memctl: Memctl, core: &pcre2_rs::CompileContext) -> Self {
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

    /// The context of the library with the numbers of this one.
    fn numbers(&self) -> pcre2_rs::CompileContext {
        let mut core = pcre2_rs::CompileContext::new();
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
    pub fn set(&mut self, setter: impl FnOnce(&mut pcre2_rs::CompileContext) -> i32) -> i32 {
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

    /// The context of the library for a compilation, with the guard of the
    /// caller and the tables that the pointer of the caller has now. Its
    /// memory, and that of the copy of the tables, which a pattern may
    /// share with others, is that of Rust, as the original asks the caller
    /// for none.
    ///
    /// # Safety
    ///
    /// The tables of the caller are still alive.
    pub unsafe fn core(&self) -> pcre2_rs::CompileContext {
        // SAFETY: the caller promises the tables.
        with_memctl(Memctl::DEFAULT, || unsafe { self.make_core() })
    }

    /// # Safety
    ///
    /// As for `core`.
    unsafe fn make_core(&self) -> pcre2_rs::CompileContext {
        let mut core = self.numbers();
        if !self.tables.is_null() {
            // SAFETY: the caller promises the tables.
            core.set_character_tables(Some(unsafe { shared_tables(self.tables) }));
        }
        if let Some(guard) = self.stack_guard {
            let data = Data(self.stack_guard_data);
            core.set_compile_recursion_guard(Some(Arc::new(move |depth| {
                let data = data;
                // SAFETY: the caller of the setter promises the function.
                unsafe { guard(depth, data.0) != 0 }
            })));
        }
        core
    }
}

/// The copies of the tables of callers, by their address. Patterns compiled
/// with tables at one address and with the same contents share one copy, so
/// that serialization takes them as the same tables like the original.
static TABLE_COPIES: Mutex<Vec<(usize, Weak<[u8; TABLES_LENGTH]>)>> = Mutex::new(Vec::new());

/// The shared copy of the tables at an address.
///
/// # Safety
///
/// `tables` points to tables of `TABLES_LENGTH` bytes.
unsafe fn shared_tables(tables: *const u8) -> Tables {
    // SAFETY: the caller promises tables of this length.
    let contents = unsafe { tables.cast::<[u8; TABLES_LENGTH]>().read_unaligned() };
    let mut copies = TABLE_COPIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    copies.retain(|(_, copy)| copy.strong_count() > 0);
    let found = copies
        .iter()
        .filter(|(address, _)| *address == tables.addr())
        .filter_map(|(_, copy)| copy.upgrade())
        .find(|copy| **copy == contents);
    let copy = found.unwrap_or_else(|| {
        let copy = Arc::new(contents);
        copies.push((tables.addr(), Arc::downgrade(&copy)));
        copy
    });
    Tables::Shared(copy)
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
    fn numbers(&self) -> pcre2_rs::MatchContext<U> {
        let mut core = pcre2_rs::MatchContext::default();
        core.set_offset_limit(self.offset_limit);
        core.set_heap_limit(self.heap_limit);
        core.set_match_limit(self.match_limit);
        core.set_depth_limit(self.depth_limit);
        core
    }

    /// Runs a setter of the context of the library and keeps the limits
    /// that it set.
    pub fn set(&mut self, setter: impl FnOnce(&mut pcre2_rs::MatchContext<U>) -> i32) -> i32 {
        let mut core = self.numbers();
        let rc = setter(&mut core);
        self.offset_limit = core.offset_limit();
        self.heap_limit = core.heap_limit();
        self.match_limit = core.match_limit();
        self.depth_limit = core.depth_limit();
        rc
    }

    /// Whether the caller set a callout of any kind.
    pub fn has_callouts(&self) -> bool {
        self.callout.is_some()
            || self.substitute_callout.is_some()
            || self.substitute_case_callout.is_some()
    }

    /// The context of the library for a call, with the callouts of the
    /// caller. The call works with it as the original copies what it needs
    /// at the start, so that a callout may change or free the context. Its
    /// memory is that of Rust, as the original asks the caller for none.
    pub fn core(&self) -> pcre2_rs::MatchContext<U> {
        with_memctl(Memctl::DEFAULT, || self.make_core())
    }

    fn make_core(&self) -> pcre2_rs::MatchContext<U> {
        let mut core = self.numbers();
        let data = self.callout_data;
        core.set_callout(self.callout.map(|f| callout_of(f, data)));
        let data = self.substitute_callout_data;
        core.set_substitute_callout(
            self.substitute_callout
                .map(|f| substitute_callout_of(f, data)),
        );
        let data = self.substitute_case_callout_data;
        core.set_substitute_case_callout(
            self.substitute_case_callout
                .map(|f| case_callout_of(f, data)),
        );
        core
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

const _: () = assert!(size_of::<GeneralContext>() == 24 && size_of::<ConvertContext>() == 32);

// SAFETY: the context starts with its functions.
unsafe impl CallerObject for ConvertContext {}

impl ConvertContext {
    /// The context of the library with the same settings.
    pub fn core(&self) -> pcre2_rs::ConvertContext {
        let mut context = pcre2_rs::ConvertContext::new();
        context.set_glob_separator(self.glob_separator);
        context.set_glob_escape(self.glob_escape);
        context
    }

    /// Runs a setter of the context of the library and keeps what it set.
    pub fn set(&mut self, setter: impl FnOnce(&mut pcre2_rs::ConvertContext) -> i32) -> i32 {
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
        _ => {
            crate::allocator::note_caller_functions();
            Memctl {
                malloc: Some(malloc.unwrap_or(libc::malloc)),
                free: Some(free.unwrap_or(libc::free)),
                data,
            }
        }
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
    let context = CompileContext::from_core(memctl, &pcre2_rs::CompileContext::new());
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
    let defaults = pcre2_rs::MatchContext::<U>::default();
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
    let defaults = pcre2_rs::ConvertContext::new();
    let context = ConvertContext {
        memctl,
        glob_separator: defaults.glob_separator(),
        glob_escape: defaults.glob_escape(),
    };
    new_caller_object(&memctl, context)
}

/// `pcre2_set_character_tables()`. The context keeps the pointer, and the
/// tables are read when a pattern is compiled. A pattern has a copy of
/// them, so that they need not live as long as the patterns. Null selects
/// the default tables.
///
/// # Safety
///
/// `ccontext` is null or a live context, and `tables` is null or points to
/// tables of `PCRE2_CONFIG_TABLES_LENGTH` bytes while the context compiles.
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
