//! Functions of the C library that the original calls itself. On Windows
//! the library is the universal C runtime, which programs of current
//! compilers use, or `msvcrt.dll` with the feature `msvcrt`, and its
//! functions are found when they are first needed.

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

    /// The C runtime of the programs that the library serves.
    const RUNTIME: &CStr = if cfg!(feature = "msvcrt") {
        c"msvcrt.dll"
    } else {
        c"ucrtbase.dll"
    };

    /// Looks for a library in the system directory alone.
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0800;

    /// The module of the C runtime, loaded once from the system directory,
    /// as an address. It stays loaded.
    fn ucrt() -> Option<usize> {
        static MODULE: OnceLock<Option<usize>> = OnceLock::new();
        *MODULE.get_or_init(|| {
            // SAFETY: the name ends with a zero, and no file handle is
            // given.
            let module = unsafe {
                LoadLibraryExA(
                    RUNTIME.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                )
            };
            (!module.is_null()).then_some(module as usize)
        })
    }

    /// A function of the C runtime.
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

/// `-S` of pcre2test, a limit of `mib` MiB for the stack of the process, as
/// the original sets it with `setrlimit()`. Gives the text of an error,
/// after "pcre2test: ". The original builds it on Windows and on systems
/// without `setrlimit()` with no support for it, as the port does on the
/// systems whose `struct rlimit` it does not know.
pub fn set_stack_size(mib: u64) -> Result<(), String> {
    stack::set_size(mib)
}

#[cfg(all(
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ),
    target_pointer_width = "64",
    not(target_arch = "mips64"),
    not(miri)
))]
mod stack {
    use std::ffi::{c_char, c_int, CStr};

    /// `struct rlimit` of these systems, whose `rlim_t` has 64 bits.
    #[repr(C)]
    struct Rlimit {
        current: u64,
        maximum: u64,
    }

    unsafe extern "C" {
        fn getrlimit(resource: c_int, limit: *mut Rlimit) -> c_int;
        fn setrlimit(resource: c_int, limit: *const Rlimit) -> c_int;
        fn strerror(errno: c_int) -> *const c_char;
    }

    const RLIMIT_STACK: c_int = 3;
    const RLIM_INFINITY: u64 = if cfg!(any(target_os = "linux", target_os = "android")) {
        u64::MAX
    } else {
        i64::MAX as u64
    };

    /// pcre2test.c, main(), the option -S.
    pub fn set_size(mib: u64) -> Result<(), String> {
        if mib > i32::MAX as u64 / (1024 * 1024) {
            return Err("Argument for -S is too big".into());
        }
        let mut old = Rlimit {
            current: 0,
            maximum: 0,
        };
        // SAFETY: the structure has the layout of `struct rlimit`. The
        // original ignores a failure, which leaves the zeros.
        unsafe { getrlimit(RLIMIT_STACK, &mut old) };
        let new = Rlimit {
            current: mib * 1024 * 1024,
            maximum: old.maximum,
        };
        if new.maximum != RLIM_INFINITY && new.current > new.maximum {
            let hard = match new.maximum {
                max if max % (1024 * 1024) == 0 => format!("{}MiB", max / (1024 * 1024)),
                max if max % 1024 == 0 => format!("{}KiB", max / 1024),
                max => format!("{max} bytes"),
            };
            return Err(format!(
                "requested stack size {mib}MiB is greater than hard limit {hard}"
            ));
        }
        if old.current != RLIM_INFINITY
            && old.current <= i32::MAX as u64
            && new.current > old.current
        {
            // SAFETY: as above.
            if unsafe { setrlimit(RLIMIT_STACK, &new) } != 0 {
                let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                // SAFETY: strerror() gives a string that ends with a zero.
                let text = unsafe {
                    let text = strerror(errno);
                    if text.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr(text).to_string_lossy().into_owned()
                    }
                };
                return Err(format!("setting stack size {mib}MiB failed: {text}"));
            }
        }
        Ok(())
    }
}

#[cfg(not(all(
    any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ),
    target_pointer_width = "64",
    not(target_arch = "mips64"),
    not(miri)
)))]
mod stack {
    pub fn set_size(_mib: u64) -> Result<(), String> {
        Err("-S is not supported on this OS".into())
    }
}

/// An argument of a program as the C library gives it to `main()`: in the
/// code page of the system on Windows, as it is elsewhere.
pub fn ansi_argument(arg: &std::ffi::OsStr) -> Vec<u8> {
    ansi::argument(arg)
}

/// Bytes in the code page of the system as a string of the system, so that a
/// program that gets it as an argument sees the same bytes, as when the
/// original passes them on with `_spawnvp()`.
pub fn ansi_to_os(bytes: &[u8]) -> std::ffi::OsString {
    ansi::to_os(bytes)
}

#[cfg(all(windows, not(miri)))]
mod ansi {
    use std::ffi::{c_char, c_void, OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    pub fn to_os(bytes: &[u8]) -> OsString {
        let Ok(length) = i32::try_from(bytes.len()) else {
            return OsString::from(String::from_utf8_lossy(bytes).into_owned());
        };
        if length == 0 {
            return OsString::new();
        }
        // SAFETY: the first call only measures. The second one writes at
        // most the measured number of units into a buffer of that size.
        unsafe {
            let needed = MultiByteToWideChar(
                CP_ACP,
                0,
                bytes.as_ptr().cast(),
                length,
                std::ptr::null_mut(),
                0,
            );
            let mut wide = vec![0u16; usize::try_from(needed).unwrap_or(0)];
            let written = MultiByteToWideChar(
                CP_ACP,
                0,
                bytes.as_ptr().cast(),
                length,
                wide.as_mut_ptr(),
                needed,
            );
            wide.truncate(usize::try_from(written).unwrap_or(0));
            OsString::from_wide(&wide)
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            bytes: *const c_char,
            bytes_length: i32,
            wide: *mut u16,
            wide_length: i32,
        ) -> i32;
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

    pub fn to_os(bytes: &[u8]) -> std::ffi::OsString {
        std::ffi::OsString::from(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// `isatty()` of the C library for one of the standard streams, 0 to 2,
/// which the original asks for a terminal. On Windows it is true for a
/// console and for other devices of characters, and false for the pipes of
/// terminals such as mintty.
pub fn c_isatty(fd: i32) -> bool {
    terminal::isatty(fd)
}

/// Reads a line of the standard input with `fgets()` of the C library, as
/// the original reads from a terminal, with its newline. Nothing at the end.
pub fn c_stdin_line() -> Option<Vec<u8>> {
    terminal::stdin_line()
}

/// Writes to the standard output with `fwrite()` of the C library in binary
/// mode, as the original does, and flushes it. False when the C library is
/// not at hand.
pub fn c_write_stdout(bytes: &[u8]) -> bool {
    terminal::write_stdout(bytes)
}

/// `feof(stdin)` of the C library, or nothing when the C library is not at
/// hand. pcre2grep of the original reads its standard input with the stream
/// functions below, in binary mode.
pub fn c_stdin_eof() -> Option<bool> {
    terminal::stdin_eof()
}

/// `setbuf(stdin, NULL)`, which pcre2grep of the original calls before it
/// searches the standard input with `-m`.
pub fn c_stdin_unbuffer() {
    terminal::stdin_unbuffer();
}

/// `ftell(stdin)`, negative when it fails.
pub fn c_stdin_tell() -> i64 {
    terminal::stdin_tell()
}

/// `fseek(stdin, position, SEEK_SET)` with the `long` of C.
pub fn c_stdin_seek(position: i64) {
    terminal::stdin_seek(position);
}

/// `fread(buffer, 1, length, stdin)`.
pub fn c_stdin_read(buffer: &mut [u8]) -> usize {
    terminal::stdin_read(buffer)
}

/// `fgetc(stdin)`, nothing at the end.
pub fn c_stdin_byte() -> Option<u8> {
    terminal::stdin_byte()
}

#[cfg(all(windows, not(miri)))]
mod terminal {
    use std::ffi::{c_char, c_int, c_long, c_void};
    use std::sync::OnceLock;

    use super::function;

    type Isatty = unsafe extern "C" fn(c_int) -> c_int;
    type Iob = unsafe extern "C" fn(u32) -> *mut c_void;
    type IobArray = unsafe extern "C" fn() -> *mut c_void;

    /// The standard streams. The universal C runtime gives each with
    /// `__acrt_iob_func()`, and `msvcrt.dll` gives the array of them with
    /// `__iob_func()`.
    enum Streams {
        Ucrt(Iob),
        Msvcrt(IobArray),
    }

    /// The `FILE` of `msvcrt.dll`, for the size of the entries of its
    /// array.
    #[repr(C)]
    struct MsvcrtFile {
        _ptr: *mut c_char,
        _cnt: c_int,
        _base: *mut c_char,
        _flag: c_int,
        _file: c_int,
        _charbuf: c_int,
        _bufsiz: c_int,
        _tmpfname: *mut c_char,
    }
    type Fgets = unsafe extern "C" fn(*mut c_char, c_int, *mut c_void) -> *mut c_char;
    type Fwrite = unsafe extern "C" fn(*const c_void, usize, usize, *mut c_void) -> usize;
    type Fflush = unsafe extern "C" fn(*mut c_void) -> c_int;
    type Setmode = unsafe extern "C" fn(c_int, c_int) -> c_int;
    type Fread = unsafe extern "C" fn(*mut c_void, usize, usize, *mut c_void) -> usize;
    type Fgetc = unsafe extern "C" fn(*mut c_void) -> c_int;
    type Feof = unsafe extern "C" fn(*mut c_void) -> c_int;
    type Ftell = unsafe extern "C" fn(*mut c_void) -> c_long;
    type Fseek = unsafe extern "C" fn(*mut c_void, c_long, c_int) -> c_int;
    type Setbuf = unsafe extern "C" fn(*mut c_void, *mut c_char);

    /// The functions of the runtime for the standard streams.
    struct Crt {
        isatty: Isatty,
        iob: Streams,
        fgets: Fgets,
        fwrite: Fwrite,
        fflush: Fflush,
        fread: Fread,
        fgetc: Fgetc,
        feof: Feof,
        ftell: Ftell,
        fseek: Fseek,
        setbuf: Setbuf,
    }

    fn crt() -> Option<&'static Crt> {
        static CRT: OnceLock<Option<Crt>> = OnceLock::new();
        CRT.get_or_init(|| {
            let (isatty, iob, fgets, fwrite, fflush, setmode) = (
                function(c"_isatty")?,
                streams()?,
                function(c"fgets")?,
                function(c"fwrite")?,
                function(c"fflush")?,
                function(c"_setmode")?,
            );
            let (fread, fgetc, feof, ftell, fseek, setbuf) = (
                function(c"fread")?,
                function(c"fgetc")?,
                function(c"feof")?,
                function(c"ftell")?,
                function(c"fseek")?,
                function(c"setbuf")?,
            );
            // SAFETY: the functions have these types. The standard input
            // and output go into binary mode once, as in main() of the
            // programs of the original.
            unsafe {
                let setmode = std::mem::transmute::<*mut c_void, Setmode>(setmode);
                const O_BINARY: c_int = 0x8000;
                setmode(0, O_BINARY);
                setmode(1, O_BINARY);
                Some(Crt {
                    isatty: std::mem::transmute::<*mut c_void, Isatty>(isatty),
                    iob,
                    fgets: std::mem::transmute::<*mut c_void, Fgets>(fgets),
                    fwrite: std::mem::transmute::<*mut c_void, Fwrite>(fwrite),
                    fflush: std::mem::transmute::<*mut c_void, Fflush>(fflush),
                    fread: std::mem::transmute::<*mut c_void, Fread>(fread),
                    fgetc: std::mem::transmute::<*mut c_void, Fgetc>(fgetc),
                    feof: std::mem::transmute::<*mut c_void, Feof>(feof),
                    ftell: std::mem::transmute::<*mut c_void, Ftell>(ftell),
                    fseek: std::mem::transmute::<*mut c_void, Fseek>(fseek),
                    setbuf: std::mem::transmute::<*mut c_void, Setbuf>(setbuf),
                })
            }
        })
        .as_ref()
    }

    fn streams() -> Option<Streams> {
        // SAFETY: the functions have these types.
        unsafe {
            if let Some(iob) = function(c"__acrt_iob_func") {
                return Some(Streams::Ucrt(std::mem::transmute::<*mut c_void, Iob>(iob)));
            }
            let array = function(c"__iob_func")?;
            Some(Streams::Msvcrt(
                std::mem::transmute::<*mut c_void, IobArray>(array),
            ))
        }
    }

    impl Crt {
        /// The standard input for 0 and the standard output for 1.
        fn stream(&self, n: u32) -> *mut c_void {
            match self.iob {
                // SAFETY: the runtime has the standard streams.
                Streams::Ucrt(iob) => unsafe { iob(n) },
                Streams::Msvcrt(array) => {
                    // SAFETY: the array has the three standard streams.
                    let first = unsafe { array() };
                    first.wrapping_byte_add(n as usize * std::mem::size_of::<MsvcrtFile>())
                }
            }
        }
    }

    pub fn isatty(fd: i32) -> bool {
        // SAFETY: isatty() takes any number and answers 0 for a bad one.
        crt().is_some_and(|crt| unsafe { (crt.isatty)(fd) } != 0)
    }

    pub fn stdin_line() -> Option<Vec<u8>> {
        let crt = crt()?;
        let mut line = Vec::new();
        let mut buffer = [0u8; 1024];
        loop {
            // SAFETY: the stream is the standard input of the runtime, and
            // fgets() writes at most the size of the buffer, ending with a
            // zero.
            let read = unsafe {
                let stdin = crt.stream(0);
                (crt.fgets)(buffer.as_mut_ptr().cast(), buffer.len() as c_int, stdin)
            };
            if read.is_null() {
                return (!line.is_empty()).then_some(line);
            }
            let length = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            line.extend_from_slice(&buffer[..length]);
            if line.ends_with(b"\n") || length < buffer.len() - 1 {
                return Some(line);
            }
        }
    }

    pub fn write_stdout(bytes: &[u8]) -> bool {
        let Some(crt) = crt() else {
            return false;
        };
        // SAFETY: the stream is the standard output of the runtime, and
        // fwrite() reads the given number of bytes.
        unsafe {
            let stdout = crt.stream(1);
            (crt.fwrite)(bytes.as_ptr().cast(), 1, bytes.len(), stdout);
            (crt.fflush)(stdout);
        }
        true
    }

    pub fn stdin_eof() -> Option<bool> {
        let crt = crt()?;
        // SAFETY: the stream is the standard input of the runtime.
        Some(unsafe { (crt.feof)(crt.stream(0)) } != 0)
    }

    pub fn stdin_unbuffer() {
        if let Some(crt) = crt() {
            // SAFETY: the stream is the standard input of the runtime.
            unsafe { (crt.setbuf)(crt.stream(0), std::ptr::null_mut()) };
        }
    }

    pub fn stdin_tell() -> i64 {
        // SAFETY: the stream is the standard input of the runtime.
        crt().map_or(-1, |crt| i64::from(unsafe { (crt.ftell)(crt.stream(0)) }))
    }

    pub fn stdin_seek(position: i64) {
        // A position past the `long` of C cannot come from ftell().
        let (Some(crt), Ok(position)) = (crt(), c_long::try_from(position)) else {
            return;
        };
        // SAFETY: the stream is the standard input of the runtime.
        unsafe { (crt.fseek)(crt.stream(0), position, 0) };
    }

    pub fn stdin_read(buffer: &mut [u8]) -> usize {
        // SAFETY: the stream is the standard input of the runtime, and
        // fread() writes at most the length of the buffer.
        crt().map_or(0, |crt| unsafe {
            (crt.fread)(buffer.as_mut_ptr().cast(), 1, buffer.len(), crt.stream(0))
        })
    }

    pub fn stdin_byte() -> Option<u8> {
        let crt = crt()?;
        // SAFETY: the stream is the standard input of the runtime.
        u8::try_from(unsafe { (crt.fgetc)(crt.stream(0)) }).ok()
    }
}

#[cfg(any(not(windows), miri))]
mod terminal {
    use std::io::{BufRead, IsTerminal};

    pub fn isatty(fd: i32) -> bool {
        match fd {
            0 => std::io::stdin().is_terminal(),
            1 => std::io::stdout().is_terminal(),
            2 => std::io::stderr().is_terminal(),
            _ => false,
        }
    }

    pub fn stdin_line() -> Option<Vec<u8>> {
        let mut line = Vec::new();
        match std::io::stdin().lock().read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line),
        }
    }

    pub fn write_stdout(_bytes: &[u8]) -> bool {
        false
    }

    pub fn stdin_eof() -> Option<bool> {
        None
    }

    pub fn stdin_unbuffer() {}

    pub fn stdin_tell() -> i64 {
        -1
    }

    pub fn stdin_seek(_position: i64) {}

    pub fn stdin_read(_buffer: &mut [u8]) -> usize {
        0
    }

    pub fn stdin_byte() -> Option<u8> {
        None
    }
}

/// The names that `FindFirstFile()` and `FindNextFile()` of Windows give
/// for a pattern with `*` and `?`, without `.` and `..`, as pcre2grep of
/// the original reads a directory or a wildcard there. Nothing when the
/// search finds nothing or fails. Elsewhere it is always nothing.
pub fn find_files(pattern: &std::path::Path) -> Option<Vec<std::ffi::OsString>> {
    find::files(pattern)
}

#[cfg(all(windows, not(miri)))]
mod find {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    /// `WIN32_FIND_DATAW`.
    #[repr(C)]
    struct FindData {
        attributes: u32,
        times: [u32; 6],
        size_high: u32,
        size_low: u32,
        reserved: [u32; 2],
        file_name: [u16; 260],
        alternate_file_name: [u16; 14],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FindFirstFileW(name: *const u16, data: *mut FindData) -> *mut c_void;
        fn FindNextFileW(handle: *mut c_void, data: *mut FindData) -> i32;
        fn FindClose(handle: *mut c_void) -> i32;
    }

    const INVALID_HANDLE_VALUE: *mut c_void = usize::MAX as *mut c_void;

    pub fn files(pattern: &std::path::Path) -> Option<Vec<OsString>> {
        let wide: Vec<u16> = pattern.as_os_str().encode_wide().chain([0]).collect();
        let mut data = FindData {
            attributes: 0,
            times: [0; 6],
            size_high: 0,
            size_low: 0,
            reserved: [0; 2],
            file_name: [0; 260],
            alternate_file_name: [0; 14],
        };
        // SAFETY: the name ends with a zero, and the data has the layout
        // of WIN32_FIND_DATAW.
        let handle = unsafe { FindFirstFileW(wide.as_ptr(), &raw mut data) };
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut names = Vec::new();
        loop {
            let length = data.file_name.iter().position(|&c| c == 0).unwrap_or(260);
            let name = &data.file_name[..length];
            if name != [u16::from(b'.')] && name != [u16::from(b'.'); 2] {
                names.push(OsString::from_wide(name));
            }
            // SAFETY: the handle is open, and the data has the layout of
            // WIN32_FIND_DATAW.
            if unsafe { FindNextFileW(handle, &raw mut data) } == 0 {
                break;
            }
        }
        // SAFETY: the handle is open and is closed once.
        unsafe { FindClose(handle) };
        Some(names)
    }
}

#[cfg(any(not(windows), miri))]
mod find {
    pub fn files(_pattern: &std::path::Path) -> Option<Vec<std::ffi::OsString>> {
        None
    }
}

/// The attributes of the console of the standard output, or of the console
/// of the process when the output goes elsewhere, as `init_colour_output()`
/// of pcre2grep finds them. Nothing without a console.
pub fn console_attributes() -> Option<u16> {
    console::attributes()
}

/// Sets the attributes of the console of the standard output, which
/// pcre2grep uses for colour on a console.
pub fn set_console_attribute(attributes: u16) {
    console::set_attribute(attributes);
}

#[cfg(all(windows, not(miri)))]
mod console {
    use std::ffi::c_void;

    /// `CONSOLE_SCREEN_BUFFER_INFO`.
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        size: [i16; 2],
        cursor: [i16; 2],
        attributes: u16,
        window: [i16; 4],
        maximum: [i16; 2],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetStdHandle(which: u32) -> *mut c_void;
        fn GetConsoleScreenBufferInfo(handle: *mut c_void, info: *mut Info) -> i32;
        fn SetConsoleTextAttribute(handle: *mut c_void, attributes: u16) -> i32;
        fn CreateFileA(
            name: *const std::ffi::c_char,
            access: u32,
            share: u32,
            security: *mut c_void,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;

    pub fn attributes() -> Option<u16> {
        let mut info = Info::default();
        // SAFETY: the handle is the standard output, and the information
        // has the layout of CONSOLE_SCREEN_BUFFER_INFO.
        unsafe {
            if GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &raw mut info) != 0 {
                return Some(info.attributes);
            }
            // The original tries the console of the process, CONOUT$.
            const GENERIC_READ_WRITE: u32 = 0x8000_0000 | 0x4000_0000;
            const FILE_SHARE_WRITE: u32 = 2;
            const OPEN_EXISTING: u32 = 3;
            let console = CreateFileA(
                c"CONOUT$".as_ptr(),
                GENERIC_READ_WRITE,
                FILE_SHARE_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if console.is_null() || console as isize == -1 {
                return None;
            }
            let found = GetConsoleScreenBufferInfo(console, &raw mut info) != 0;
            CloseHandle(console);
            found.then_some(info.attributes)
        }
    }

    pub fn set_attribute(attributes: u16) {
        // SAFETY: the handle is the standard output.
        unsafe {
            SetConsoleTextAttribute(GetStdHandle(STD_OUTPUT_HANDLE), attributes);
        }
    }
}

#[cfg(any(not(windows), miri))]
mod console {
    pub fn attributes() -> Option<u16> {
        None
    }

    pub fn set_attribute(_attributes: u16) {}
}
