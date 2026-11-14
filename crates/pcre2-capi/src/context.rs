//! The contexts of the interface. After pcre2_context.c.
//!
//! A context of the interface keeps the context of the library. Its block
//! records the memory functions of the general context it was made with,
//! and copies of it use them too.

use std::ffi::{c_int, c_void};
use std::sync::{Arc, Mutex, Weak};

use pcre2_rs::internal::TABLES_LENGTH;
use pcre2_rs::{CodeUnit, Tables, PCRE2_ERROR_NULL};

use crate::caller::{new_caller_object, CallerObject};
use crate::libc;
use crate::memctl::{self, FreeFn, MallocFn, Memctl};

/// `pcre2_general_context`, the memory functions of the caller.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct GeneralContext {
    pub memctl: Memctl,
}

// SAFETY: the context starts with its functions.
unsafe impl CallerObject for GeneralContext {}

/// `pcre2_compile_context`.
#[derive(Clone)]
pub struct CompileContext {
    pub inner: pcre2_rs::CompileContext,
    /// The character tables of the caller, which the original keeps as a
    /// pointer and reads when it compiles. Null for the default tables.
    pub tables: *const u8,
}

impl CompileContext {
    /// The context of the library for a compilation, with the tables that
    /// the pointer of the caller has now.
    ///
    /// # Safety
    ///
    /// The tables of the caller are still alive.
    pub unsafe fn for_compile(&self) -> pcre2_rs::CompileContext {
        let mut inner = self.inner.clone();
        if !self.tables.is_null() {
            // SAFETY: the caller promises the tables.
            inner.set_character_tables(Some(unsafe { shared_tables(self.tables) }));
        }
        inner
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

/// `pcre2_match_context`.
#[derive(Clone)]
pub struct MatchContext<U: CodeUnit> {
    pub inner: pcre2_rs::MatchContext<U>,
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

/// A copy of a context in a block with the memory functions of the
/// original. Null gives null.
///
/// # Safety
///
/// `context` is null or a live context of `new_object`.
pub unsafe fn copy<T: Clone>(context: *const T) -> *mut T {
    // SAFETY: the caller promises a live context.
    match unsafe { context.as_ref() } {
        // SAFETY: as above. The header lies before the context, out of
        // the reach of a reference to it.
        Some(value) => memctl::new_object(&unsafe { memctl::memctl_of(context.cast()) }, || {
            value.clone()
        }),
        None => std::ptr::null_mut(),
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
    let context = CompileContext {
        inner: pcre2_rs::CompileContext::new(),
        tables: std::ptr::null(),
    };
    // SAFETY: the caller promises a live context.
    memctl::new_object(&unsafe { memctl_from(gcontext) }, || context)
}

/// `pcre2_match_context_create()`.
///
/// # Safety
///
/// `gcontext` is null or a live general context.
pub unsafe fn match_context_create<U: CodeUnit>(
    gcontext: *const GeneralContext,
) -> *mut MatchContext<U> {
    let context = MatchContext {
        inner: pcre2_rs::MatchContext::default(),
    };
    // SAFETY: the caller promises a live context.
    memctl::new_object(&unsafe { memctl_from(gcontext) }, || context)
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
            context.inner.set_character_tables(None)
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
    let data = Data(data);
    let guard = guard.map(|guard| -> pcre2_rs::StackGuard {
        Arc::new(move |depth| {
            let data = data;
            // SAFETY: the caller of the setter promises the function.
            unsafe { guard(depth, data.0) != 0 }
        })
    });
    // SAFETY: the caller promises a live context.
    unsafe {
        set(ccontext, |context| {
            context.inner.set_compile_recursion_guard(guard)
        })
    }
}
