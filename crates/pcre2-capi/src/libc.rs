//! Functions of the C library that the original calls itself. On Windows
//! the library is the universal C runtime, which programs of current
//! compilers use, and its functions are found when they are first needed.

use std::ffi::c_void;

#[cfg(all(windows, not(miri)))]
mod ucrt {
    use std::ffi::{c_char, c_void, CStr};
    use std::sync::OnceLock;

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

    type Malloc = unsafe extern "C" fn(usize) -> *mut c_void;
    type Free = unsafe extern "C" fn(*mut c_void);

    /// `malloc()` and `free()` of the runtime.
    pub fn memory() -> Option<(Malloc, Free)> {
        static MEMORY: OnceLock<Option<(Malloc, Free)>> = OnceLock::new();
        *MEMORY.get_or_init(|| {
            let (malloc, free) = (function(c"malloc")?, function(c"free")?);
            // SAFETY: the functions have these types.
            Some(unsafe {
                (
                    std::mem::transmute::<*mut c_void, Malloc>(malloc),
                    std::mem::transmute::<*mut c_void, Free>(free),
                )
            })
        })
    }

    pub unsafe fn malloc(size: usize) -> *mut c_void {
        match memory() {
            // SAFETY: an ordinary call of malloc().
            Some((malloc, _)) => unsafe { malloc(size) },
            None => std::ptr::null_mut(),
        }
    }

    pub unsafe fn free(block: *mut c_void) {
        if let Some((_, free)) = memory() {
            // SAFETY: the caller promises a block of malloc().
            unsafe { free(block) }
        }
    }
}

#[cfg(all(windows, not(miri)))]
pub use ucrt::function;
#[cfg(all(windows, not(miri)))]
use ucrt::{free as c_free, malloc as c_malloc};

#[cfg(any(not(windows), miri))]
unsafe extern "C" {
    #[link_name = "malloc"]
    fn c_malloc(size: usize) -> *mut c_void;
    #[link_name = "free"]
    fn c_free(block: *mut c_void);
}

/// `malloc()` of the C library as a memory function of a general context,
/// which the original uses when the caller gives only a function to free.
pub unsafe extern "C" fn malloc(size: usize, _data: *mut c_void) -> *mut c_void {
    // SAFETY: an ordinary call of malloc().
    unsafe { c_malloc(size) }
}

/// `free()` of the C library as a memory function of a general context,
/// which the original uses when the caller gives only a function to get
/// memory.
pub unsafe extern "C" fn free(block: *mut c_void, _data: *mut c_void) {
    // SAFETY: the caller promises a block of malloc().
    unsafe { c_free(block) }
}
