//! Runs one case of `maint/bench.py` in a loop, for timing and for
//! `maint/profile.py`.
//!
//! Usage: bench <case> [seconds]

use std::time::{Duration, Instant};

use pcre2_rs::{compile, dfa_match, match_pattern, MatchData, PCRE2_CASELESS, PCRE2_UTF};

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

    let (pattern, options, subject, dfa): (&[u8], u32, &[u8], bool) = match name {
        "literal" => (b"zebra", 0, &text, false),
        "literal-found" => (br"labore\. The", 0, &text, false),
        "caseless" => (b"ZEBRA", PCRE2_CASELESS, &text, false),
        "alternation" => (b"zebra|giraffe|elephant", 0, &text, false),
        "class-scan" => (b"[0-9]{4}-[0-9]{2}", 0, &text, false),
        "words" => (br"\b\w+ing\b", 0, &text, false),
        "date-or-mail" => (
            br"(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)|[a-z]+@[a-z]+\.(com|org)",
            0,
            &mail,
            false,
        ),
        "backtrack" => (b"(a|b|ab)*c", 0, &ab, false),
        "nested-groups" => (b"((a+)(b+))+c", 0, &aabb, false),
        "lazy-dot" => (b"<.*?>", 0, &lazy, false),
        "greedy-dot" => (b"^.*dog", 0, &text[..600], false),
        "utf-letters" => ("\\p{L}+ые".as_bytes(), PCRE2_UTF, &utf_text, false),
        "utf-caseless" => (
            "КАЛИМЕРА|köln".as_bytes(),
            PCRE2_UTF | PCRE2_CASELESS,
            &utf_text,
            false,
        ),
        "dfa-alternation" => (b"fox|dog|cat", 0, &text, true),
        _ => {
            eprintln!("unknown case {name}");
            std::process::exit(2);
        }
    };

    let code = compile(pattern, options, None).expect("the pattern compiles");
    let mut data = MatchData::from_pattern(&code);
    let mut workspace = vec![0; 1000];
    let deadline = Duration::from_secs_f64(seconds);
    let start = Instant::now();
    let mut count = 0u64;
    let mut rc = 0;
    while start.elapsed() < deadline {
        for _ in 0..100 {
            rc = if dfa {
                dfa_match(&code, subject, 0, 0, &mut data, None, &mut workspace)
            } else {
                match_pattern(&code, subject, 0, 0, &mut data, None)
            };
        }
        count += 100;
    }
    let each = start.elapsed().as_secs_f64() / count as f64;
    println!("{name}: {:.2} us, rc {rc}", each * 1e6);
}
