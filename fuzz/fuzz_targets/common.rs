// Shared by the fuzz targets. The first eight bytes of an input are the
// compile options and the match options, as in pcre2_fuzzsupport.c of the
// original, and the rest is split at zero bytes.

use pcre2_oxide::raw::{MatchContext, PCRE2_NO_UTF_CHECK};

/// The options of an input and its parts after them.
pub struct Input<'a> {
    pub compile_options: u32,
    pub match_options: u32,
    pub parts: Vec<&'a [u8]>,
}

/// Splits `data` into the options and at most `count` parts. The last part
/// keeps any further zero bytes.
pub fn split(data: &[u8], count: usize) -> Option<Input<'_>> {
    let (head, rest) = data.split_first_chunk::<8>()?;
    let word = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    // With PCRE2_NO_UTF_CHECK the caller promises valid UTF, and a broken
    // promise is undefined in the original, so the fuzzer never makes it.
    Some(Input {
        compile_options: word(0) & !PCRE2_NO_UTF_CHECK,
        match_options: word(4) & !PCRE2_NO_UTF_CHECK,
        parts: rest.splitn(count, |&b| b == 0).collect(),
    })
}

/// Low limits keep every run short, so that a slow pattern shows up as a
/// timeout only when the limits fail to stop it.
pub fn context() -> MatchContext {
    let mut context = MatchContext::new();
    context.set_match_limit(100_000);
    context.set_depth_limit(1_000);
    context.set_heap_limit(1_024);
    context
}
