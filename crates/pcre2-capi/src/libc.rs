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
        fn LoadLibraryExA(name: *const c_char, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    /// Looks for a library in the system directory alone.
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0800;

    /// The module of the universal C runtime, loaded once from the system
    /// directory, as an address. It stays loaded.
    fn ucrt() -> Option<usize> {
        static MODULE: OnceLock<Option<usize>> = OnceLock::new();
        *MODULE.get_or_init(|| {
            // SAFETY: the name ends with a zero, and no file handle is
            // given.
            let module = unsafe {
                LoadLibraryExA(
                    c"ucrtbase.dll".as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
            (!module.is_null()).then_some(module as usize)
        })
    }

    /// A function of the universal C runtime.
    pub fn function(name: &CStr) -> Option<*mut c_void> {
        let module = ucrt()? as *mut c_void;
        // SAFETY: the module is loaded, and the name ends with a zero.
        let address = unsafe { GetProcAddress(module, name.as_ptr()) };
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

/// Opens a file with `fopen()` of the C library, as the test program of the
/// original opens its input and output files, and closes it again. Gives
/// the text of `strerror()` for the error when the file cannot be opened.
/// `write` opens it for writing, which creates the file or empties it.
pub fn fopen_error(path: &std::path::Path, write: bool) -> Option<String> {
    crt_files::fopen_error(path, write)
}

#[cfg(all(windows, not(miri)))]
mod crt_files {
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::os::windows::ffi::OsStrExt;

    use super::function;

    type Wfopen = unsafe extern "C" fn(*const u16, *const u16) -> *mut c_void;
    type Fclose = unsafe extern "C" fn(*mut c_void) -> c_int;
    type Errno = unsafe extern "C" fn() -> *mut c_int;
    type Strerror = unsafe extern "C" fn(c_int) -> *const c_char;

    pub fn fopen_error(path: &std::path::Path, write: bool) -> Option<String> {
        let (wfopen, fclose, errno, strerror) = (
            function(c"_wfopen")?,
            function(c"fclose")?,
            function(c"_errno")?,
            function(c"strerror")?,
        );
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mode: &[u16] = if write {
            &[b'w' as u16, b'b' as u16, 0]
        } else {
            &[b'r' as u16, 0]
        };
        // SAFETY: the functions have these types, and the strings end with
        // a zero. A stream that opens is closed at once.
        unsafe {
            let wfopen = std::mem::transmute::<*mut c_void, Wfopen>(wfopen);
            let fclose = std::mem::transmute::<*mut c_void, Fclose>(fclose);
            let errno = std::mem::transmute::<*mut c_void, Errno>(errno);
            let strerror = std::mem::transmute::<*mut c_void, Strerror>(strerror);
            let file = wfopen(wide.as_ptr(), mode.as_ptr());
            if !file.is_null() {
                fclose(file);
                return None;
            }
            let text = strerror(*errno());
            (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned())
        }
    }
}

#[cfg(all(not(windows), not(miri)))]
mod crt_files {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::os::unix::ffi::OsStrExt;

    unsafe extern "C" {
        fn fopen(path: *const c_char, mode: *const c_char) -> *mut c_void;
        fn fclose(file: *mut c_void) -> c_int;
        fn strerror(errno: c_int) -> *const c_char;
    }

    pub fn fopen_error(path: &std::path::Path, write: bool) -> Option<String> {
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mode = if write { c"wb" } else { c"rb" };
        // SAFETY: the strings end with a zero. A stream that opens is
        // closed at once.
        unsafe {
            let file = fopen(path.as_ptr(), mode.as_ptr());
            if !file.is_null() {
                fclose(file);
                return None;
            }
            let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            let text = strerror(errno);
            (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned())
        }
    }
}

#[cfg(miri)]
mod crt_files {
    pub fn fopen_error(_path: &std::path::Path, _write: bool) -> Option<String> {
        None
    }
}

/// An argument of a program as the C library gives it to `main()`: in the
/// code page of the system on Windows, as it is elsewhere.
pub fn ansi_argument(arg: &std::ffi::OsStr) -> Vec<u8> {
    ansi::argument(arg)
}

#[cfg(all(windows, not(miri)))]
mod ansi {
    use std::ffi::{c_char, c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn WideCharToMultiByte(
            code_page: u32,
            flags: u32,
            wide: *const u16,
            wide_length: i32,
            bytes: *mut c_char,
            bytes_length: i32,
            default_char: *const c_char,
            used_default: *mut c_void,
        ) -> i32;
    }

    /// The code page of the system for programs without Unicode, `CP_ACP`.
    const CP_ACP: u32 = 0;

    pub fn argument(arg: &OsStr) -> Vec<u8> {
        let wide: Vec<u16> = arg.encode_wide().collect();
        let Ok(length) = i32::try_from(wide.len()) else {
            return arg.as_encoded_bytes().to_vec();
        };
        if length == 0 {
            return Vec::new();
        }
        // SAFETY: the first call only measures. The second one writes at
        // most the measured number of bytes into a buffer of that size.
        unsafe {
            let needed = WideCharToMultiByte(
                CP_ACP,
                0,
                wide.as_ptr(),
                length,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            let Ok(size) = usize::try_from(needed) else {
                return arg.as_encoded_bytes().to_vec();
            };
            let mut bytes = vec![0u8; size];
            let written = WideCharToMultiByte(
                CP_ACP,
                0,
                wide.as_ptr(),
                length,
                bytes.as_mut_ptr().cast(),
                needed,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            bytes.truncate(usize::try_from(written).unwrap_or(0));
            bytes
        }
    }
}

#[cfg(any(not(windows), miri))]
mod ansi {
    pub fn argument(arg: &std::ffi::OsStr) -> Vec<u8> {
        arg.as_encoded_bytes().to_vec()
    }
}
