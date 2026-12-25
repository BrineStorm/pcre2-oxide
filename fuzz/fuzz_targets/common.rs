// Shared by the fuzz targets. An input starts with twelve bytes. They are the
// compile options and the match options, as in pcre2_fuzzsupport.c of the
// original, the start offset, the width and what the callouts do. The rest
// is split at zero bytes. fuzz/seeds.py writes inputs in this form.

// No target uses all of it.
#![allow(dead_code)]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use pcre2_oxide::raw::{
    CaseText, CodeUnit, CompileContext, MatchContext, PCRE2_ERROR_CALLOUT, PCRE2_ERROR_NOMATCH,
    PCRE2_NO_UTF_CHECK,
};

/// Takes the check of the subject away. Two searches of invalid UTF without it
/// may differ.
pub const NO_CHECK: u32 = PCRE2_NO_UTF_CHECK;

/// A limit on the size of the compiled pattern keeps a case small. Repeats of
/// repeats copy their groups.
pub fn compile_context() -> CompileContext {
    let mut context = CompileContext::new();
    context.set_max_pattern_compiled_length(4 << 20);
    context
}

/// What an input says, with its parts after that.
pub struct Input<'a> {
    pub compile_options: u32,
    pub match_options: u32,
    pub start: u16,
    pub width: u8,
    pub callout: u8,
    parts: Vec<&'a [u8]>,
}

/// Splits `data` into at most `count` parts. The last part keeps any further
/// zero bytes.
pub fn split(data: &[u8], count: usize) -> Option<Input<'_>> {
    let (head, rest) = data.split_first_chunk::<12>()?;
    let word = |i: usize| u32::from_le_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
    // PCRE2_NO_UTF_CHECK stays, also with invalid UTF. The original leaves the
    // result undefined, and the port must not panic.
    Some(Input {
        compile_options: word(0),
        match_options: word(4),
        start: u16::from_le_bytes([head[8], head[9]]),
        width: head[10],
        callout: head[11],
        parts: rest.splitn(count, |&b| b == 0).collect(),
    })
}

/// Calls the function for the width of the input.
#[macro_export]
macro_rules! in_its_width {
    ($run:ident, $input:expr) => {
        match $input.width % 3 {
            0 => $run::<u8>(&$input),
            1 => $run::<u16>(&$input),
            _ => $run::<u32>(&$input),
        }
    };
}

impl Input<'_> {
    /// A part as it is, which is empty when the input ends before it.
    pub fn bytes(&self, part: usize) -> &[u8] {
        self.parts.get(part).copied().unwrap_or_default()
    }

    /// A part in the code units of a width. Valid UTF-8 becomes the same
    /// characters. Other text becomes one unit for each byte, and the byte
    /// 255 starts a unit of two bytes. So there are lone surrogates and high
    /// units too.
    pub fn text<U: CodeUnit>(&self, part: usize) -> Vec<U> {
        let bytes = self.bytes(part);
        let units: Vec<u32> = match std::str::from_utf8(bytes) {
            _ if U::WIDTH == 8 => bytes.iter().map(|&byte| byte.into()).collect(),
            Ok(text) if U::WIDTH == 16 => text.encode_utf16().map(u32::from).collect(),
            Ok(text) => text.chars().map(u32::from).collect(),
            Err(_) => {
                let mut units = Vec::new();
                let mut rest = bytes;
                while let Some((&first, after)) = rest.split_first() {
                    rest = after;
                    units.push(match *after {
                        [high, low, ..] if first == 0xff => {
                            rest = &after[2..];
                            // In 32 bits some units are above all characters.
                            let top = if high > 0xf0 { 0x7fff_0000 } else { 0 };
                            let unit = u32::from_be_bytes([0, 0, high, low]);
                            if U::WIDTH == 32 {
                                top | unit
                            } else {
                                unit
                            }
                        }
                        _ => first.into(),
                    });
                }
                units
            }
        };
        units.into_iter().map(U::from_u32).collect()
    }

    /// The start offset for a subject. One past its end is an error that the
    /// matchers have to give.
    pub fn start<U>(&self, subject: &[U]) -> usize {
        usize::from(self.start) % (subject.len() + 2)
    }

    /// Low limits keep every run short, so that a slow pattern shows up as a
    /// timeout only when the limits fail to stop it. The match limit counts
    /// anew at each start, and the work limit is for the whole search. The callouts count
    /// their calls from the start in each context.
    pub fn context<U: CodeUnit>(&self) -> MatchContext<U> {
        let mut context = MatchContext::default();
        context.set_match_limit(100_000);
        context.set_depth_limit(1_000);
        context.set_heap_limit(1_024);
        context.set_work_limit(1_000_000);
        if self.callout == 0 {
            return context;
        }
        // The callout with this number gives a result other than zero.
        let last = u32::from(self.callout & 0x1f);
        let kind = self.callout >> 6;
        let calls = AtomicU32::new(0);
        context.set_callout(Some(Arc::new(move |block| {
            let end = block.subject.len();
            assert!(block.start_match <= end && block.current_position <= end);
            let set = block.offset_vector.iter().filter(|&o| o != usize::MAX);
            assert!({ set }.all(|offset| offset <= end));
            match calls.fetch_add(1, Ordering::Relaxed) == last {
                true => [0, 1, PCRE2_ERROR_NOMATCH, PCRE2_ERROR_CALLOUT][usize::from(kind)],
                false => 0,
            }
        })));
        context.set_substitute_callout(Some(Arc::new(move |block| {
            let [start, end] = block.output_offsets;
            assert!(start <= end && end <= block.output.len());
            match block.subscount == last {
                true => [0, 1, -1, 0][usize::from(kind)],
                false => 0,
            }
        })));
        if self.callout & 0x20 != 0 {
            // Writes the text twice, so the result grows.
            context.set_substitute_case_callout(Some(Arc::new(|text, buffer: &mut [U], _| {
                let text = match text {
                    CaseText::Apart(text) => text.to_vec(),
                    CaseText::InPlace(range) => buffer[range].to_vec(),
                };
                for (to, from) in buffer.iter_mut().zip(text.iter().chain(&text)) {
                    *to = *from;
                }
                2 * text.len()
            })));
        }
        context
    }
}
