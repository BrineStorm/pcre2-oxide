//! Runs one case of `maint/bench.py` in a loop, for timing and for
//! `maint/profile.py`.
//!
//! Usage: bench <case> [seconds]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use pcre2_oxide::raw::{
    compile, dfa_match, match_pattern, substitute, MatchData, PCRE2_CASELESS,
    PCRE2_SUBSTITUTE_GLOBAL, PCRE2_UTF,
};

/// How a case runs: a match, a DFA match, a compilation or a global
/// substitution with a replacement.
enum Run<'a> {
    Match,
    Dfa,
    Compile,
    Substitute(&'a [u8]),
}

/// The system allocator with a count of the allocations, which the bench
/// reports for one operation.
struct Counting;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

/// The sizes of the first allocations after `TRACE` is set, for
/// `BENCH_TRACE=1`.
static TRACE: AtomicU64 = AtomicU64::new(0);
static SIZES: [AtomicU64; 32] = [const { AtomicU64::new(0) }; 32];

fn note(size: u64) {
    let at = TRACE.load(Ordering::Relaxed);
    if at > 0 && (at as usize) <= SIZES.len() {
        SIZES[at as usize - 1].store(size, Ordering::Relaxed);
        TRACE.store(at + 1, Ordering::Relaxed);
    }
}

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        note(layout.size() as u64);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { System.dealloc(block, layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        note(size as u64 + (1 << 40));
        unsafe { System.realloc(block, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn repeat(text: &str, times: usize) -> Vec<u8> {
    text.repeat(times).into_bytes()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let name = args.get(1).map_or("date-or-mail", String::as_str);
    let seconds: f64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3.0);

    let text = repeat(
        "The quick brown fox jumps over the lazy dog. Lorem ipsum dolor sit amet, \
         consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore. ",
        40,
    );
    let mut mail = vec![b'x'; 200];
    mail.extend_from_slice(b" mail john@example.com on 2026-11-13");
    let utf_text = repeat("Добрый день, мир! Grüße aus Köln. Καλημέρα κόσμε. ", 40);
    let ab: Vec<u8> = b"ab".repeat(12);
    let aabb: Vec<u8> = [b"aabb".repeat(30), b"c".to_vec()].concat();
    let lazy: Vec<u8> = [vec![b'x'; 300], b"<tag>".to_vec()].concat();

    let (pattern, options, subject, run): (&[u8], u32, &[u8], Run) = match name {
        "literal" => (b"zebra", 0, &text, Run::Match),
        "literal-found" => (br"labore\. The", 0, &text, Run::Match),
        "caseless" => (b"ZEBRA", PCRE2_CASELESS, &text, Run::Match),
        "alternation" => (b"zebra|giraffe|elephant", 0, &text, Run::Match),
        "class-scan" => (b"[0-9]{4}-[0-9]{2}", 0, &text, Run::Match),
        "words" => (br"\b\w+ing\b", 0, &text, Run::Match),
        "date-or-mail" => (
            br"(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)|[a-z]+@[a-z]+\.(com|org)",
            0,
            &mail,
            Run::Match,
        ),
        "backtrack" => (b"(a|b|ab)*c", 0, &ab, Run::Match),
        "nested-groups" => (b"((a+)(b+))+c", 0, &aabb, Run::Match),
        "lazy-dot" => (b"<.*?>", 0, &lazy, Run::Match),
        "greedy-dot" => (b"^.*dog", 0, &text[..600], Run::Match),
        "utf-letters" => ("\\p{L}+ые".as_bytes(), PCRE2_UTF, &utf_text, Run::Match),
        "utf-caseless" => (
            "КАЛИМЕРА|köln".as_bytes(),
            PCRE2_UTF | PCRE2_CASELESS,
            &utf_text,
            Run::Match,
        ),
        "dfa-alternation" => (b"fox|dog|cat", 0, &text, Run::Dfa),
        "compile-date-or-mail" => (
            br"(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)|[a-z]+@[a-z]+\.(com|org)",
            0,
            b"",
            Run::Compile,
        ),
        "compile-classes" => (
            br"^[A-Za-z_][\w.-]*@(?:[a-z0-9-]+\.)+[a-z]{2,}$",
            0,
            b"",
            Run::Compile,
        ),
        "substitute-words" => (br"\b(\w)(\w*)\b", 0, &text, Run::Substitute(b"$2$1")),
        "substitute-literal" => (b"dog", 0, &text, Run::Substitute(b"cat")),
        _ => {
            eprintln!("unknown case {name}");
            std::process::exit(2);
        }
    };

    let code = compile(pattern, options, None).expect("the pattern compiles");
    let mut data = MatchData::from_pattern(&code);
    let mut workspace = vec![0; 1000];
    let mut output = vec![0u8; 4 * subject.len().max(1)];
    if std::env::var_os("BENCH_TRACE").is_some() {
        // One operation with the sizes of its allocations; a realloc shows
        // its new size plus 2^40.
        TRACE.store(1, Ordering::Relaxed);
        let _ = compile(pattern, options, None);
        let count = TRACE.swap(0, Ordering::Relaxed) - 1;
        let sizes: Vec<u64> = SIZES[..count as usize]
            .iter()
            .map(|size| size.load(Ordering::Relaxed))
            .collect();
        println!("compile allocations: {sizes:?}");
    }
    let deadline = Duration::from_secs_f64(seconds);
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    let start = Instant::now();
    let mut count = 0u64;
    let mut rc = 0;
    while start.elapsed() < deadline {
        for _ in 0..100 {
            rc = match run {
                Run::Match => match_pattern(&code, subject, 0, 0, &mut data, None),
                Run::Dfa => dfa_match(&code, subject, 0, 0, &mut data, None, &mut workspace),
                Run::Compile => compile(pattern, options, None).map_or(-1, |_| 0),
                Run::Substitute(replacement) => {
                    let mut length = output.len();
                    substitute(
                        &code,
                        subject,
                        0,
                        PCRE2_SUBSTITUTE_GLOBAL,
                        None,
                        None,
                        replacement,
                        &mut output,
                        &mut length,
                    )
                }
            };
        }
        count += 100;
    }
    let each = start.elapsed().as_secs_f64() / count as f64;
    let allocations = (ALLOCATIONS.load(Ordering::Relaxed) - allocations) as f64 / count as f64;
    println!(
        "{name}: {:.2} us, rc {rc}, {allocations:.1} allocations",
        each * 1e6
    );
}
