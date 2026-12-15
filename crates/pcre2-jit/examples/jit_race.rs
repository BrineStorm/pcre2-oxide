//! Times the port and the original in one process, each on its interpreter
//! and with its native code, in short batches in turn, so that all four see
//! the same state of the machine.
//!
//! Usage: jit_race <libpcre2-8.dll with JIT> <seconds per case> [filter]
//!
//! The environment variable `CORE` pins the process to one logical core.
//! Each line gives the best time in microseconds. The first table is the
//! time of the matches, the second one the time of the compilation.

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("jit_race loads the original with the loader of Windows");
    std::process::exit(2);
}

#[cfg(windows)]
mod windows {
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::hint::black_box;
    use std::time::Instant;

    use pcre2_oxide::raw::{compile, match_pattern, Code, MatchData};
    use pcre2_oxide_jit::JitExt;

    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        fn GetCurrentProcess() -> *mut c_void;
        fn SetProcessAffinityMask(process: *mut c_void, mask: usize) -> c_int;
        fn SetPriorityClass(process: *mut c_void, class: u32) -> c_int;
    }

    const HIGH_PRIORITY_CLASS: u32 = 0x80;
    const CASELESS: u32 = 0x0000_0008;
    const NO_JIT: u32 = 0x0000_2000;
    const JIT_COMPLETE: u32 = 1;

    type Compile = unsafe extern "C" fn(
        *const u8,
        usize,
        u32,
        *mut c_int,
        *mut usize,
        *mut c_void,
    ) -> *mut c_void;
    type JitCompile = unsafe extern "C" fn(*mut c_void, u32) -> c_int;
    type Free = unsafe extern "C" fn(*mut c_void);
    type DataCreate = unsafe extern "C" fn(*const c_void, *mut c_void) -> *mut c_void;
    type ContextCreate = unsafe extern "C" fn(*mut c_void) -> *mut c_void;
    type StackCreate = unsafe extern "C" fn(usize, usize, *mut c_void) -> *mut c_void;
    type StackAssign = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
    type Ovector = unsafe extern "C" fn(*mut c_void) -> *mut usize;
    type Match = unsafe extern "C" fn(
        *const c_void,
        *const u8,
        usize,
        usize,
        u32,
        *mut c_void,
        *mut c_void,
    ) -> c_int;

    /// The functions of the original.
    struct Library {
        compile: Compile,
        jit_compile: JitCompile,
        free: Free,
        data_create: DataCreate,
        data_free: Free,
        ovector: Ovector,
        matcher: Match,
        /// A match context with a stack for the native code. The 32 KiB
        /// that it has by default are too few for some cases.
        context: *mut c_void,
    }

    fn load(path: &str) -> Library {
        let name = CString::new(path).expect("a path without zeros");
        // SAFETY: the name is a string with a zero at its end.
        let module = unsafe { LoadLibraryA(name.as_ptr()) };
        assert!(!module.is_null(), "the library does not load: {path}");
        let symbol = |name: &str| {
            let name = CString::new(name).expect("a name without zeros");
            // SAFETY: the module is loaded and the name ends with a zero.
            let found = unsafe { GetProcAddress(module, name.as_ptr()) };
            assert!(!found.is_null(), "the library has no {name:?}");
            found
        };
        // SAFETY: the functions of the C library have these signatures,
        // pcre2.h.
        unsafe {
            let context_create = std::mem::transmute::<*mut c_void, ContextCreate>(symbol(
                "pcre2_match_context_create_8",
            ));
            let stack_create =
                std::mem::transmute::<*mut c_void, StackCreate>(symbol("pcre2_jit_stack_create_8"));
            let stack_assign =
                std::mem::transmute::<*mut c_void, StackAssign>(symbol("pcre2_jit_stack_assign_8"));
            let context = context_create(std::ptr::null_mut());
            let stack = stack_create(32 << 10, 8 << 20, std::ptr::null_mut());
            assert!(!context.is_null() && !stack.is_null(), "no JIT stack");
            stack_assign(context, std::ptr::null_mut(), stack);
            Library {
                context,
                compile: std::mem::transmute::<*mut c_void, Compile>(symbol("pcre2_compile_8")),
                jit_compile: std::mem::transmute::<*mut c_void, JitCompile>(symbol(
                    "pcre2_jit_compile_8",
                )),
                free: std::mem::transmute::<*mut c_void, Free>(symbol("pcre2_code_free_8")),
                data_create: std::mem::transmute::<*mut c_void, DataCreate>(symbol(
                    "pcre2_match_data_create_from_pattern_8",
                )),
                data_free: std::mem::transmute::<*mut c_void, Free>(symbol(
                    "pcre2_match_data_free_8",
                )),
                ovector: std::mem::transmute::<*mut c_void, Ovector>(symbol(
                    "pcre2_get_ovector_pointer_8",
                )),
                matcher: std::mem::transmute::<*mut c_void, Match>(symbol("pcre2_match_8")),
            }
        }
    }

    /// A pattern of the original with its native code and match data.
    struct Original<'a> {
        library: &'a Library,
        code: *mut c_void,
        data: *mut c_void,
    }

    impl<'a> Original<'a> {
        fn new(library: &'a Library, pattern: &[u8], options: u32, jit: bool) -> Self {
            let (mut error, mut offset) = (0, 0usize);
            // SAFETY: the pattern and the outputs are live for the calls.
            unsafe {
                let code = (library.compile)(
                    pattern.as_ptr(),
                    pattern.len(),
                    options,
                    &mut error,
                    &mut offset,
                    std::ptr::null_mut(),
                );
                assert!(!code.is_null(), "the pattern does not compile: {error}");
                if jit {
                    let rc = (library.jit_compile)(code, JIT_COMPLETE);
                    assert_eq!(rc, 0, "the original gives no native code");
                }
                let data = (library.data_create)(code, std::ptr::null_mut());
                assert!(!data.is_null(), "no match data");
                Original {
                    library,
                    code,
                    data,
                }
            }
        }

        fn find(&mut self, subject: &[u8], start: usize, options: u32) -> Option<(usize, usize)> {
            // SAFETY: the pattern and the match data live as long as this
            // value, and a match sets the first pair of the ovector.
            unsafe {
                let rc = (self.library.matcher)(
                    self.code,
                    subject.as_ptr(),
                    subject.len(),
                    start,
                    options,
                    self.data,
                    self.library.context,
                );
                no_error(rc);
                let ovector = (self.library.ovector)(self.data);
                (rc > 0).then(|| (*ovector, *ovector.add(1)))
            }
        }
    }

    impl Drop for Original<'_> {
        fn drop(&mut self) {
            // SAFETY: both blocks came from this library and are not used
            // again.
            unsafe {
                (self.library.data_free)(self.data);
                (self.library.free)(self.code);
            }
        }
    }

    /// A pattern of the port with its match data.
    struct Port {
        code: Code,
        data: MatchData,
    }

    impl Port {
        fn new(pattern: &[u8], options: u32) -> Self {
            let code = compile(pattern, options, None).expect("a valid pattern");
            let data = MatchData::from_pattern(&code);
            Port { code, data }
        }

        fn find(&mut self, subject: &[u8], start: usize, options: u32) -> Option<(usize, usize)> {
            let rc = match_pattern(&self.code, subject, start, options, &mut self.data, None);
            no_error(rc);
            match self.data.ovector() {
                [from, to, ..] if rc > 0 => Some((*from, *to)),
                _ => None,
            }
        }
    }

    /// Stops at an error, which would read as a search without a match.
    fn no_error(rc: i32) {
        assert!(rc >= -1, "a match fails with {rc}");
    }

    /// Runs the first match, or all matches one after another, and gives
    /// their number and the sum of their ends.
    fn search(
        all: bool,
        len: usize,
        mut find: impl FnMut(usize) -> Option<(usize, usize)>,
    ) -> (usize, usize) {
        let (mut start, mut count, mut ends) = (0, 0, 0);
        while let Some((from, to)) = find(start) {
            count += 1;
            ends += to;
            start = if to > from { to } else { to + 1 };
            if !all || start > len {
                break;
            }
        }
        (count, ends)
    }

    /// The best time of a call of each, in microseconds, measured in turn.
    fn race<const N: usize>(seconds: f64, runs: &mut [&mut dyn FnMut(); N]) -> [f64; N] {
        let mut best = [f64::MAX; N];
        let mut batches = [1u64; N];
        for (run, batch) in runs.iter_mut().zip(&mut batches) {
            run();
            let probe = Instant::now();
            run();
            let once = probe.elapsed().as_secs_f64().max(1e-9);
            *batch = ((0.0005 / once) as u64).clamp(1, 100_000);
        }
        let begin = Instant::now();
        while begin.elapsed().as_secs_f64() < seconds {
            for ((run, batch), best) in runs.iter_mut().zip(batches).zip(&mut best) {
                let start = Instant::now();
                for _ in 0..batch {
                    run();
                }
                *best = best.min(start.elapsed().as_secs_f64() / batch as f64);
            }
        }
        best.map(|seconds| seconds * 1e6)
    }

    struct Case {
        name: &'static str,
        pattern: &'static [u8],
        options: u32,
        subject: Vec<u8>,
        /// Whether the search goes on after the first match.
        all: bool,
    }

    /// The cases of `maint/bench.py` that have native code, and searches
    /// for all matches.
    fn cases() -> Vec<Case> {
        let text = b"The quick brown fox jumps over the lazy dog. Lorem ipsum dolor sit \
            amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore. "
            .repeat(40);
        let mut mail = vec![b'x'; 200];
        mail.extend_from_slice(b" mail john@example.com on 2026-11-13");
        let ab = b"ab".repeat(12);
        let aabb = [b"aabb".repeat(30), b"c".to_vec()].concat();
        let lazy = [vec![b'x'; 300], b"<tag>".to_vec()].concat();
        let letters = [vec![b'a'; 2000], b".".to_vec()].concat();
        let c = |name, pattern: &'static [u8], options, subject: &[u8], all| Case {
            name,
            pattern,
            options,
            subject: subject.to_vec(),
            all,
        };
        let date = br"(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)|[a-z]+@[a-z]+\.(com|org)";
        vec![
            c("literal", b"zebra", 0, &text, false),
            c("literal-found", br"labore\. The", 0, &text, false),
            c("caseless", b"ZEBRA", CASELESS, &text, false),
            c("alternation", b"zebra|giraffe|elephant", 0, &text, false),
            c("class-scan", b"[0-9]{4}-[0-9]{2}", 0, &text, false),
            c("words", br"\b\w+ing\b", 0, &text, false),
            c("date-or-mail", date, 0, &mail, false),
            c("backtrack", b"(a|b|ab)*c", 0, &ab, false),
            c("nested-groups", b"((a+)(b+))+c", 0, &aabb, false),
            c("lazy-dot", b"<.*?>", 0, &lazy, false),
            c("greedy-dot", b"^.*dog", 0, &text[..600], false),
            c("plus-backoff", br"\w+\d", 0, &text, false),
            c("group-repeat", br"(?:[a-z][a-z])+\d", 0, &text, false),
            c("frames-group", br"^(\w)+\d", 0, &letters, false),
            c("tiny-match", b"b", 0, b"abc", false),
            c("tiny-group", b"(a)(b)(c)", 0, b"abc", false),
            c("all-words", br"\w+", 0, &text, true),
            c("all-pairs", br"(\w+) (\w+)", 0, &text, true),
            c("all-literal", b"dog", 0, &text, true),
            c("all-branches", b"fox|dog|lorem|elit", 0, &text, true),
        ]
    }

    fn line(name: &str, times: [f64; 4]) {
        let [port, port_jit, original, original_jit] = times;
        println!(
            "{name:15} {port:10.3} {port_jit:10.3} {original:10.3} {original_jit:10.3}   {:6.2} {:6.2}",
            port_jit / port,
            port_jit / original_jit
        );
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        let (Some(path), Some(seconds)) = (args.get(1), args.get(2)) else {
            eprintln!("usage: jit_race <libpcre2-8.dll with JIT> <seconds per case> [filter]");
            std::process::exit(2);
        };
        let library = load(path);
        let seconds: f64 = seconds.parse().expect("seconds as a number");
        let filter = args.get(3).map_or("", String::as_str);
        if let Some(core) = std::env::var("CORE")
            .ok()
            .and_then(|core| core.parse::<u32>().ok())
            .and_then(|core| 1usize.checked_shl(core))
        {
            // SAFETY: plain calls on the current process.
            unsafe {
                SetProcessAffinityMask(GetCurrentProcess(), core);
                SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
            }
        }
        let cases: Vec<Case> = cases()
            .into_iter()
            .filter(|case| case.name.contains(filter))
            .collect();
        let head = "port   port jit   original  orig. jit   gain   jit/jit";
        println!("{:15}       {head}", "matches");
        for case in &cases {
            let (subject, len, all) = (&case.subject[..], case.subject.len(), case.all);
            let mut interpreted = Port::new(case.pattern, case.options);
            let mut native = Port::new(case.pattern, case.options);
            if let Err(e) = native.code.jit() {
                println!("{:15} {e}", case.name);
                continue;
            }
            let mut plain = Original::new(&library, case.pattern, case.options, false);
            let mut jit = Original::new(&library, case.pattern, case.options, true);
            // All four give the same matches first, so that a failure does
            // not read as speed.
            let found = [
                search(all, len, |at| interpreted.find(subject, at, NO_JIT)),
                search(all, len, |at| native.find(subject, at, 0)),
                search(all, len, |at| plain.find(subject, at, NO_JIT)),
                search(all, len, |at| jit.find(subject, at, 0)),
            ];
            assert!(
                found.iter().all(|one| *one == found[0]),
                "{found:?} on {}",
                case.name
            );
            let times = race(
                seconds,
                &mut [
                    &mut || {
                        black_box(search(all, len, |at| interpreted.find(subject, at, NO_JIT)));
                    },
                    &mut || {
                        black_box(search(all, len, |at| native.find(subject, at, 0)));
                    },
                    &mut || {
                        black_box(search(all, len, |at| plain.find(subject, at, NO_JIT)));
                    },
                    &mut || {
                        black_box(search(all, len, |at| jit.find(subject, at, 0)));
                    },
                ],
            );
            line(case.name, times);
        }
        println!("\n{:15}       {head}", "compilation");
        for case in &cases {
            let (pattern, options) = (case.pattern, case.options);
            if Port::new(pattern, options).code.jit().is_err() {
                continue;
            }
            let times = race(
                seconds,
                &mut [
                    &mut || {
                        black_box(Port::new(pattern, options));
                    },
                    &mut || {
                        let port = Port::new(pattern, options);
                        black_box(port.code.jit().is_ok());
                    },
                    &mut || {
                        black_box(Original::new(&library, pattern, options, false).code);
                    },
                    &mut || {
                        black_box(Original::new(&library, pattern, options, true).code);
                    },
                ],
            );
            line(case.name, times);
        }
    }
}
