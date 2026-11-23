//! Times the same cases through two builds of the C library in one process,
//! in short batches in turn, so that both see the same state of the
//! machine. `maint/perf_guard.py` runs it to find a slower build.
//!
//! Usage: race <before.dll> <after.dll> <seconds per case> [filter]
//!
//! The environment variable `CORE` pins the process to one logical core.
//! Each line gives the best time of one call through each library and their
//! ratio.

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("race loads the libraries with the loader of Windows");
    std::process::exit(2);
}

#[cfg(windows)]
mod windows {
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::time::Instant;

    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        fn GetCurrentProcess() -> *mut c_void;
        fn SetProcessAffinityMask(process: *mut c_void, mask: usize) -> c_int;
        fn SetPriorityClass(process: *mut c_void, class: u32) -> c_int;
    }

    const AUTO_CALLOUT: u32 = 0x0000_0004;
    const CASELESS: u32 = 0x0000_0008;
    const DOTALL: u32 = 0x0000_0020;
    const UTF: u32 = 0x0008_0000;
    const SUBSTITUTE_GLOBAL: u32 = 0x0000_0100;
    const HIGH_PRIORITY_CLASS: u32 = 0x80;

    type Compile = unsafe extern "C" fn(
        *const u8,
        usize,
        u32,
        *mut c_int,
        *mut usize,
        *mut c_void,
    ) -> *mut c_void;
    type Free = unsafe extern "C" fn(*mut c_void);
    type DataCreate = unsafe extern "C" fn(*const c_void, *mut c_void) -> *mut c_void;
    type Match = unsafe extern "C" fn(
        *const c_void,
        *const u8,
        usize,
        usize,
        u32,
        *mut c_void,
        *mut c_void,
    ) -> c_int;
    type DfaMatch = unsafe extern "C" fn(
        *const c_void,
        *const u8,
        usize,
        usize,
        u32,
        *mut c_void,
        *mut c_void,
        *mut c_int,
        usize,
    ) -> c_int;
    type Substitute = unsafe extern "C" fn(
        *const c_void,
        *const u8,
        usize,
        usize,
        u32,
        *mut c_void,
        *mut c_void,
        *const u8,
        usize,
        *mut u8,
        *mut usize,
    ) -> c_int;

    struct Library {
        compile: Compile,
        free: Free,
        data_free: Free,
        data_create: DataCreate,
        matcher: Match,
        dfa: DfaMatch,
        substitute: Substitute,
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
            Library {
                compile: std::mem::transmute::<*mut c_void, Compile>(symbol("pcre2_compile_8")),
                free: std::mem::transmute::<*mut c_void, Free>(symbol("pcre2_code_free_8")),
                data_free: std::mem::transmute::<*mut c_void, Free>(symbol(
                    "pcre2_match_data_free_8",
                )),
                data_create: std::mem::transmute::<*mut c_void, DataCreate>(symbol(
                    "pcre2_match_data_create_from_pattern_8",
                )),
                matcher: std::mem::transmute::<*mut c_void, Match>(symbol("pcre2_match_8")),
                dfa: std::mem::transmute::<*mut c_void, DfaMatch>(symbol("pcre2_dfa_match_8")),
                substitute: std::mem::transmute::<*mut c_void, Substitute>(symbol(
                    "pcre2_substitute_8",
                )),
            }
        }
    }

    /// A pattern and a subject, with how the subject is searched.
    struct Case {
        name: &'static str,
        pattern: Vec<u8>,
        options: u32,
        subject: Vec<u8>,
        run: Run,
    }

    #[derive(Clone, Copy)]
    enum Run {
        Match,
        Dfa,
        Compile,
        Substitute(&'static [u8]),
    }

    /// The cases of `maint/bench.py` and more, each for one part of the
    /// engine.
    fn cases() -> Vec<Case> {
        let text: Vec<u8> = "The quick brown fox jumps over the lazy dog. Lorem ipsum dolor sit \
             amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore. "
            .repeat(40)
            .into_bytes();
        let mut mail = vec![b'x'; 200];
        mail.extend_from_slice(b" mail john@example.com on 2026-11-13");
        let utf_text = "Добрый день, мир! Grüße aus Köln. Καλημέρα κόσμε. "
            .repeat(40)
            .into_bytes();
        let ab = b"ab".repeat(12);
        let aabb = [b"aabb".repeat(30), b"c".to_vec()].concat();
        let lazy = [vec![b'x'; 300], b"<tag>".to_vec()].concat();
        let letters = [vec![b'a'; 2000], b".".to_vec()].concat();
        // 130 groups that never run make each frame wider than 256 words.
        let wide = |tail: &str| format!("(?:{}){{0}}{tail}", "(q)".repeat(130)).into_bytes();
        let (wide_nested, wide_frames) = (wide("((a+)(b+))+c"), wide(r"^(?:\w)+\d"));
        let mut nozed: Vec<u8> = text
            .iter()
            .map(|&unit| if unit == b'z' { b's' } else { unit })
            .cycle()
            .take(100_000)
            .collect();
        nozed.extend_from_slice(b" zebra");
        let c = |name, pattern: &[u8], options, subject: &[u8], run| Case {
            name,
            pattern: pattern.to_vec(),
            options,
            subject: subject.to_vec(),
            run,
        };
        let m = Run::Match;
        vec![
            c("literal", b"zebra", 0, &text, m),
            c("literal-found", br"labore\. The", 0, &text, m),
            c("caseless", b"ZEBRA", CASELESS, &text, m),
            c("alternation", b"zebra|giraffe|elephant", 0, &text, m),
            c("class-scan", b"[0-9]{4}-[0-9]{2}", 0, &text, m),
            c("words", br"\b\w+ing\b", 0, &text, m),
            c(
                "date-or-mail",
                br"(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)|[a-z]+@[a-z]+\.(com|org)",
                0,
                &mail,
                m,
            ),
            c("backtrack", b"(a|b|ab)*c", 0, &ab, m),
            c("nested-groups", b"((a+)(b+))+c", 0, &aabb, m),
            c("lazy-dot", b"<.*?>", 0, &lazy, m),
            c("greedy-dot", b"^.*dog", 0, &text[..600], m),
            c("utf-letters", "\\p{L}+ые".as_bytes(), UTF, &utf_text, m),
            c(
                "utf-caseless",
                "КАЛИМЕРА|köln".as_bytes(),
                UTF | CASELESS,
                &utf_text,
                m,
            ),
            c("dfa-alternation", b"fox|dog|cat", 0, &text, Run::Dfa),
            // A try at every position, two opcodes each.
            c("every-pos", b".ebra", DOTALL, &text, m),
            // A greedy repeat that backs off through all its characters.
            c("plus-backoff", br"\w+\d", 0, &text, m),
            c(
                "captures8",
                br"(\w)(\w)(\w)(\w)(\w)(\w)(\w)(\w)z",
                0,
                &text,
                m,
            ),
            c("group-repeat", br"(?:[a-z][a-z])+\d", 0, &text, m),
            c("backref", br"(\w+) \1", 0, &text, m),
            c("lazy-class", br"q.*?[xyz]", 0, &text, m),
            c("utf-dot", "д.н.,".as_bytes(), UTF, &utf_text, m),
            c(
                "branches",
                b"the cat|the dog|the fox|the cow|the pig|the hen|the bee",
                0,
                &text,
                m,
            ),
            // One try with 2000 frames, each with one failing opcode.
            c("frames-type", br"^\w+\d", 0, &letters, m),
            c("frames-lazy", br"^\w+?\d", 0, &letters, m),
            c("frames-group", br"^(?:\w)+\d", 0, &letters, m),
            c("frames-cgroup", br"^(\w)+\d", 0, &letters, m),
            c("wide-nested", &wide_nested, 0, &aabb, m),
            c("wide-frames", &wide_frames, 0, &letters, m),
            // The cost of one call that finds a match at once.
            c("tiny-match", b"b", 0, b"abc", m),
            c("tiny-group", b"(a)(b)(c)", 0, b"abc", m),
            // The items that the loop of the engine runs between views of
            // the frames, and those around them.
            c("auto-callouts", b"(?:a|b)+c", AUTO_CALLOUT, &ab, m),
            c("assertion", br"\w+(?=\d)", 0, &text, m),
            c("assertion-not", br"\w+(?!\d)", 0, &text, m),
            c("assertion-long", br"\w+(?=\d+x)", 0, &text, m),
            c("recursion", br"\((?:[^()]|(?R))*\)", 0, &text, m),
            c("condition", br"(\w)?(?(1)\d|x)", 0, &text, m),
            c("verbs", br"\w+(*SKIP)\d", 0, &text, m),
            c("accept", br"\w(?:\w(*ACCEPT))?\d", 0, &text, m),
            // The search for the first code unit over a long text without it.
            c("scan-first", b"zebra", 0, &nozed, m),
            c(
                "compile-date-or-mail",
                br"(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)|[a-z]+@[a-z]+\.(com|org)",
                0,
                b"",
                Run::Compile,
            ),
            c(
                "compile-classes",
                br"^[A-Za-z_][\w.-]*@(?:[a-z0-9-]+\.)+[a-z]{2,}$",
                0,
                b"",
                Run::Compile,
            ),
            c(
                "substitute-words",
                br"\b(\w)(\w*)\b",
                0,
                &text,
                Run::Substitute(b"$2$1"),
            ),
            c(
                "substitute-literal",
                b"dog",
                0,
                &text,
                Run::Substitute(b"cat"),
            ),
        ]
    }

    /// A compiled case in one library, with its match data and buffers.
    struct Ready<'a> {
        library: &'a Library,
        case: &'a Case,
        code: *mut c_void,
        data: *mut c_void,
        workspace: Vec<c_int>,
        output: Vec<u8>,
    }

    impl<'a> Ready<'a> {
        fn new(library: &'a Library, case: &'a Case) -> Self {
            let code = compiled(library, &case.pattern, case.options);
            // SAFETY: the pattern is compiled.
            let data = unsafe { (library.data_create)(code, std::ptr::null_mut()) };
            assert!(!data.is_null(), "no match data");
            Ready {
                library,
                case,
                code,
                data,
                workspace: vec![0; 1000],
                output: vec![0; 8 * case.subject.len().max(1)],
            }
        }

        /// Runs the case once and gives the result of the call.
        fn run(&mut self) -> i32 {
            let (library, case) = (self.library, self.case);
            let subject = &case.subject;
            let null = std::ptr::null_mut();
            // SAFETY: the pattern, the match data and the buffers live as
            // long as this value, and the lengths are theirs.
            unsafe {
                match case.run {
                    Run::Match => (library.matcher)(
                        self.code,
                        subject.as_ptr(),
                        subject.len(),
                        0,
                        0,
                        self.data,
                        null,
                    ),
                    Run::Dfa => {
                        let workspace = &mut self.workspace;
                        (library.dfa)(
                            self.code,
                            subject.as_ptr(),
                            subject.len(),
                            0,
                            0,
                            self.data,
                            null,
                            workspace.as_mut_ptr(),
                            workspace.len(),
                        )
                    }
                    Run::Compile => {
                        (library.free)(compiled(library, &case.pattern, case.options));
                        0
                    }
                    Run::Substitute(replacement) => {
                        let mut size = self.output.len();
                        let rc = (library.substitute)(
                            self.code,
                            subject.as_ptr(),
                            subject.len(),
                            0,
                            SUBSTITUTE_GLOBAL,
                            null,
                            null,
                            replacement.as_ptr(),
                            replacement.len(),
                            self.output.as_mut_ptr(),
                            &mut size,
                        );
                        assert!(rc > 0, "substitute gives {rc}");
                        rc
                    }
                }
            }
        }
    }

    impl Drop for Ready<'_> {
        fn drop(&mut self) {
            // SAFETY: both blocks came from this library and are not used
            // again.
            unsafe {
                (self.library.data_free)(self.data);
                (self.library.free)(self.code);
            }
        }
    }

    fn compiled(library: &Library, pattern: &[u8], options: u32) -> *mut c_void {
        let (mut error, mut offset) = (0, 0usize);
        // SAFETY: the pattern and the outputs are live for the call.
        let code = unsafe {
            (library.compile)(
                pattern.as_ptr(),
                pattern.len(),
                options,
                &mut error,
                &mut offset,
                std::ptr::null_mut(),
            )
        };
        assert!(!code.is_null(), "the pattern does not compile: {error}");
        code
    }

    /// Times two calls in turn and gives the best time of a call of each,
    /// in microseconds.
    /// Both libraries give the same result first, so that a revision
    /// that fails a case fast does not read as faster.
    fn race<'a>(seconds: f64, a: &mut Ready<'a>, b: &mut Ready<'a>) -> (f64, f64) {
        let (x, y) = (a.run(), b.run());
        assert_eq!(x, y, "the libraries differ on {}", a.case.name);
        let probe = Instant::now();
        a.run();
        let once = probe.elapsed().as_secs_f64().max(1e-9);
        let batch = ((0.0005 / once) as u64).clamp(1, 100_000);
        let (mut best_a, mut best_b) = (f64::MAX, f64::MAX);
        let begin = Instant::now();
        while begin.elapsed().as_secs_f64() < seconds {
            for (ready, best) in [(&mut *a, &mut best_a), (&mut *b, &mut best_b)] {
                let start = Instant::now();
                for _ in 0..batch {
                    ready.run();
                }
                *best = best.min(start.elapsed().as_secs_f64() / batch as f64);
            }
        }
        (best_a * 1e6, best_b * 1e6)
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().collect();
        if args.len() < 4 {
            eprintln!("usage: race <before.dll> <after.dll> <seconds per case> [filter]");
            std::process::exit(2);
        }
        let (before, after) = (load(&args[1]), load(&args[2]));
        let seconds: f64 = args[3].parse().expect("seconds as a number");
        let filters: Vec<&str> = args
            .get(4)
            .map_or(vec![""], |list| list.split(',').collect());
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
        for case in cases() {
            if !filters.iter().any(|filter| case.name.contains(filter)) {
                continue;
            }
            let mut a = Ready::new(&before, &case);
            let mut b = Ready::new(&after, &case);
            let (x, y) = race(seconds, &mut a, &mut b);
            println!("{:22} {x:10.4} us {y:10.4} us  x{:.3}", case.name, y / x);
        }
    }
}
