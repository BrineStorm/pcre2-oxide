//! The corpus of the requests of the original to the memory functions of
//! the caller, `tests/original_memory.txt`, written by
//! `maint/original_memory.py`. The port is compared with it kind by kind
//! as the kinds of calls move to the memory of the caller.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

const KINDS: [&str; 12] = [
    "compile",
    "context",
    "convert",
    "copy",
    "dfa",
    "match",
    "matchdata",
    "pattern",
    "serialize",
    "substitute",
    "substring",
    "tables",
];

/// A case of the corpus.
struct Case<'a> {
    width: u32,
    kind: &'a str,
    name: &'a str,
    events: Vec<&'a str>,
    result: &'a str,
}

fn corpus() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/original_memory.txt");
    std::fs::read_to_string(path).expect("the corpus of memory requests")
}

fn cases(text: &str) -> Vec<Case<'_>> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(fields.len(), 5, "{line}");
            Case {
                width: fields[0].parse().expect("a width"),
                kind: fields[1],
                name: fields[2],
                events: fields[3].split(' ').filter(|e| *e != "-").collect(),
                result: fields[4],
            }
        })
        .collect()
}

/// The size of a request or of a block given back, and whether the event
/// is a request that succeeded or a block given back.
fn size(event: &str) -> Option<(usize, bool)> {
    if let Some(request) = event.strip_prefix('+') {
        return request.parse().ok().map(|n| (n, true));
    }
    event.strip_prefix('-')?.parse().ok().map(|n| (n, false))
}

#[test]
fn corpus_of_memory_requests_has_every_kind_and_width() {
    let text = corpus();
    let cases = cases(&text);
    let mut seen = BTreeSet::new();
    for case in &cases {
        assert!([8, 16, 32].contains(&case.width), "{}", case.name);
        assert!(KINDS.contains(&case.kind), "{}", case.kind);
        assert!(!case.result.is_empty() && !case.name.is_empty());
        for event in &case.events {
            let known = matches!(*event, "-null" | "/")
                || event
                    .strip_suffix('!')
                    .is_some_and(|e| size(e).is_some_and(|(_, r)| r))
                || size(event).is_some();
            assert!(known, "{event} in {}", case.name);
        }
        seen.insert((case.width, case.kind));
    }
    assert_eq!(seen.len(), 3 * KINDS.len());
    // Every pattern of the corpus of code in 8 bits, every tenth in 16 and
    // 32 bits.
    let patterns = |width| {
        let found = cases
            .iter()
            .filter(|c| c.width == width && c.kind == "pattern");
        found.count()
    };
    assert!(patterns(8) > 4000 && patterns(16) > 400 && patterns(32) > 400);
}

#[test]
fn compiling_and_freeing_a_pattern_gives_every_block_back() {
    let text = corpus();
    for case in cases(&text).iter().filter(|c| c.kind == "pattern") {
        let mut live: HashMap<usize, i32> = HashMap::new();
        for (bytes, request) in case.events.iter().filter_map(|e| size(e)) {
            *live.entry(bytes).or_default() += if request { 1 } else { -1 };
        }
        assert!(
            live.values().all(|&count| count == 0),
            "{} bits, pattern {}: {}",
            case.width,
            case.name,
            case.events.join(" ")
        );
    }
}
