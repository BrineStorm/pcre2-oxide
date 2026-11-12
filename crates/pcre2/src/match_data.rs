//! The block that a match fills in. After pcre2_match_data.c.
//!
//! Besides the results, the block keeps the vector of backtracking frames
//! between matches, so that a block used again needs no new memory unless
//! the vector has to grow.

use crate::compile::Code;
use crate::r#match::engine::Frame;

/// The results of a match, `pcre2_match_data` of the original.
#[derive(Debug)]
pub struct MatchData {
    /// The number of pairs in the vector of offsets that a match uses.
    pub(crate) oveccount: u16,
    /// The offsets of the match and of the captured strings, two for each.
    /// It may have room for more than `oveccount` pairs.
    pub(crate) ovector: Vec<usize>,
    /// The return code of the last match.
    pub(crate) rc: i32,
    /// The mark that the last match passed back, as the name without its
    /// length.
    pub(crate) mark: Option<Vec<u8>>,
    pub(crate) subject_length: usize,
    pub(crate) start_offset: usize,
    /// The offsets of the leftmost and of the rightmost code unit that the
    /// match looked at.
    pub(crate) leftchar: usize,
    pub(crate) rightchar: usize,
    /// The offset at which the match started, or of a bad UTF character.
    pub(crate) startchar: usize,
    /// The options of the last match.
    pub(crate) options: u32,
    /// The size that the frames would take in the original, in bytes. The
    /// heap limit applies to it.
    pub(crate) heapframes_size: usize,
    /// The frames of the last match, kept for the next one.
    pub(crate) frames: Vec<Frame>,
    /// The vectors of offsets of the frames, one after another.
    pub(crate) frame_ovectors: Vec<usize>,
}

impl Clone for MatchData {
    /// A copy of the results. The frames of the last match are working
    /// memory, which can be large, and the copy starts without them.
    fn clone(&self) -> Self {
        MatchData {
            ovector: self.ovector.clone(),
            mark: self.mark.clone(),
            heapframes_size: 0,
            frames: Vec::new(),
            frame_ovectors: Vec::new(),
            ..*self
        }
    }
}

impl MatchData {
    /// A block with room for `oveccount` pairs of offsets,
    /// `pcre2_match_data_create()`. The count is at least 1 and at most
    /// 65535.
    pub fn new(oveccount: u32) -> Self {
        let oveccount = oveccount.clamp(1, u32::from(u16::MAX)) as u16;
        MatchData {
            oveccount,
            ovector: vec![0; 2 * usize::from(oveccount)],
            rc: 0,
            mark: None,
            subject_length: 0,
            start_offset: 0,
            leftchar: 0,
            rightchar: 0,
            startchar: 0,
            options: 0,
            heapframes_size: 0,
            frames: Vec::new(),
            frame_ovectors: Vec::new(),
        }
    }

    /// A block with a pair for the whole match and for each capture group
    /// of a pattern, `pcre2_match_data_create_from_pattern()`.
    pub fn from_pattern(code: &Code) -> Self {
        Self::new(u32::from(code.re.top_bracket) + 1)
    }

    /// The offsets of the match and of the captured strings,
    /// `pcre2_get_ovector_pointer()`. An unset pair has `PCRE2_UNSET`
    /// twice.
    pub fn ovector(&self) -> &[usize] {
        &self.ovector[..2 * usize::from(self.oveccount)]
    }

    /// The number of pairs in the vector of offsets,
    /// `pcre2_get_ovector_count()`.
    pub fn ovector_count(&self) -> u32 {
        u32::from(self.oveccount)
    }

    /// Lets a match use fewer pairs of the vector without a new one, as the
    /// test driver of the original does with the field. The count stays
    /// within 1 and the room of the vector.
    #[doc(hidden)]
    pub fn set_ovector_count(&mut self, count: u32) {
        let room = (self.ovector.len() / 2) as u32;
        self.oveccount = count.clamp(1, room) as u16;
    }

    /// Sets every offset that a match can use to a value, which the test
    /// driver uses to see the offsets that a match leaves alone.
    #[doc(hidden)]
    pub fn fill_ovector(&mut self, value: usize) {
        let count = 2 * usize::from(self.oveccount);
        self.ovector[..count].fill(value);
    }

    /// The return code of the last match.
    pub fn rc(&self) -> i32 {
        self.rc
    }

    /// The last mark of the match, `pcre2_get_mark()`.
    pub fn mark(&self) -> Option<&[u8]> {
        self.mark.as_deref()
    }

    /// The offset at which the match started, or the offset of a bad UTF
    /// character, `pcre2_get_startchar()`.
    pub fn startchar(&self) -> usize {
        self.startchar
    }

    /// The offset of the leftmost code unit that the match looked at.
    pub fn leftchar(&self) -> usize {
        self.leftchar
    }

    /// The offset after the rightmost code unit that the match looked at.
    pub fn rightchar(&self) -> usize {
        self.rightchar
    }

    /// The size that the backtracking frames of the last match take in the
    /// original, `pcre2_get_match_data_heapframes_size()`.
    pub fn heapframes_size(&self) -> usize {
        self.heapframes_size
    }

    /// Drops the frames that the block keeps for the next match, as the
    /// test driver of the original does before it looks for the least heap
    /// limit.
    #[doc(hidden)]
    pub fn reset_heapframes(&mut self) {
        self.frames = Vec::new();
        self.frame_ovectors = Vec::new();
        self.heapframes_size = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_of_pairs_is_kept_in_its_limits() {
        assert_eq!(MatchData::new(0).ovector_count(), 1);
        assert_eq!(MatchData::new(3).ovector().len(), 6);
        assert_eq!(MatchData::new(70_000).ovector_count(), 65_535);
        let mut data = MatchData::new(4);
        data.set_ovector_count(2);
        assert_eq!(data.ovector().len(), 4);
        data.set_ovector_count(9);
        assert_eq!(data.ovector_count(), 4);
    }
}
