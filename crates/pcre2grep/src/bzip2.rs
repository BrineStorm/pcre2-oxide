//! Reading of `.bz2` files without libbz2, the way `BZ2_bzread()` of
//! libbz2 1.0.8 reads them for pcre2grep.c (`BZ2_bzopen()`, `BZ2_bzread()`
//! in `fill_buffer()`, `BZ2_bzerror()`).
//!
//! pcre2grep prints what `BZ2_bzread()` gives it, so the port follows
//! bzlib.c and decompress.c step by step. The size of the input buffer, the
//! points where the decoder stops for input or for room, and the call in
//! which an error comes out all decide which lines of a damaged file are
//! printed. A damaged block is decoded into the same bytes as by libbz2,
//! because they are given out before the check of the block fails.
//!
//! - Only the first stream of a file is read. `BZ2_bzread()` returns 0
//!   after the end of a stream, whatever follows it.
//! - A read that fails gives no data, also not what was decoded in it.
//! - A file that does not start with `BZh1` to `BZh9` fails in the first
//!   read with `DATA_ERROR_MAGIC`. pcre2grep then opens it again as a plain
//!   file.
//! - A file that ends too early fails with `UNEXPECTED_EOF`, an empty file
//!   too.

// This file is an altered version of bzlib.c and decompress.c of libbz2
// 1.0.8 by Julian Seward, ported to Rust. The licence of bzip2 is in
// LICENCE-bzip2.md beside Cargo.toml.

use std::io::Read;

/// `BZ_MAX_UNUSED` of bzlib.h, the size of the input buffer.
const MAX_UNUSED: usize = 5000;
/// `BZ_MAX_ALPHA_SIZE`
const MAX_ALPHA_SIZE: usize = 258;
/// `BZ_MAX_CODE_LEN`
const MAX_CODE_LEN: usize = 23;
/// `BZ_N_GROUPS`
const N_GROUPS: usize = 6;
/// `BZ_G_SIZE`, the number of symbols that one selector covers.
const G_SIZE: i32 = 50;
/// `BZ_MAX_SELECTORS`
const MAX_SELECTORS: usize = 2 + 900_000 / 50;
const RUNA: i32 = 0;
const RUNB: i32 = 1;

/// `BZ2_crc32Table` of crctable.c, CRC-32 with the high bit first.
const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut c = (n as u32) << 24;
        let mut k = 0;
        while k < 8 {
            c = if c & 0x8000_0000 != 0 {
                (c << 1) ^ 0x04c1_1db7
            } else {
                c << 1
            };
            k += 1;
        }
        table[n] = c;
        n += 1;
    }
    table
};

/// `BZ2_rNums` of randtable.c, for blocks that an old bzip2 randomised.
const R_NUMS: [u16; 512] = [
    619, 720, 127, 481, 931, 816, 813, 233, 566, 247, 985, 724, 205, 454, 863, 491, 741, 242, 949,
    214, 733, 859, 335, 708, 621, 574, 73, 654, 730, 472, 419, 436, 278, 496, 867, 210, 399, 680,
    480, 51, 878, 465, 811, 169, 869, 675, 611, 697, 867, 561, 862, 687, 507, 283, 482, 129, 807,
    591, 733, 623, 150, 238, 59, 379, 684, 877, 625, 169, 643, 105, 170, 607, 520, 932, 727, 476,
    693, 425, 174, 647, 73, 122, 335, 530, 442, 853, 695, 249, 445, 515, 909, 545, 703, 919, 874,
    474, 882, 500, 594, 612, 641, 801, 220, 162, 819, 984, 589, 513, 495, 799, 161, 604, 958, 533,
    221, 400, 386, 867, 600, 782, 382, 596, 414, 171, 516, 375, 682, 485, 911, 276, 98, 553, 163,
    354, 666, 933, 424, 341, 533, 870, 227, 730, 475, 186, 263, 647, 537, 686, 600, 224, 469, 68,
    770, 919, 190, 373, 294, 822, 808, 206, 184, 943, 795, 384, 383, 461, 404, 758, 839, 887, 715,
    67, 618, 276, 204, 918, 873, 777, 604, 560, 951, 160, 578, 722, 79, 804, 96, 409, 713, 940,
    652, 934, 970, 447, 318, 353, 859, 672, 112, 785, 645, 863, 803, 350, 139, 93, 354, 99, 820,
    908, 609, 772, 154, 274, 580, 184, 79, 626, 630, 742, 653, 282, 762, 623, 680, 81, 927, 626,
    789, 125, 411, 521, 938, 300, 821, 78, 343, 175, 128, 250, 170, 774, 972, 275, 999, 639, 495,
    78, 352, 126, 857, 956, 358, 619, 580, 124, 737, 594, 701, 612, 669, 112, 134, 694, 363, 992,
    809, 743, 168, 974, 944, 375, 748, 52, 600, 747, 642, 182, 862, 81, 344, 805, 988, 739, 511,
    655, 814, 334, 249, 515, 897, 955, 664, 981, 649, 113, 974, 459, 893, 228, 433, 837, 553, 268,
    926, 240, 102, 654, 459, 51, 686, 754, 806, 760, 493, 403, 415, 394, 687, 700, 946, 670, 656,
    610, 738, 392, 760, 799, 887, 653, 978, 321, 576, 617, 626, 502, 894, 679, 243, 440, 680, 879,
    194, 572, 640, 724, 926, 56, 204, 700, 707, 151, 457, 449, 797, 195, 791, 558, 945, 679, 297,
    59, 87, 824, 713, 663, 412, 693, 342, 606, 134, 108, 571, 364, 631, 212, 174, 643, 304, 329,
    343, 97, 430, 751, 497, 314, 983, 374, 822, 928, 140, 206, 73, 263, 980, 736, 876, 478, 430,
    305, 170, 514, 364, 692, 829, 82, 855, 953, 676, 246, 369, 970, 294, 750, 807, 827, 150, 790,
    288, 923, 804, 378, 215, 828, 592, 281, 565, 555, 710, 82, 896, 831, 547, 261, 524, 462, 293,
    465, 502, 56, 661, 821, 976, 991, 658, 869, 905, 758, 745, 193, 768, 550, 608, 933, 378, 286,
    215, 979, 792, 961, 61, 688, 793, 644, 986, 403, 106, 366, 905, 644, 372, 567, 466, 434, 645,
    210, 389, 550, 919, 135, 780, 773, 635, 389, 707, 100, 626, 958, 165, 504, 920, 176, 193, 713,
    857, 265, 203, 50, 668, 108, 645, 990, 626, 197, 510, 357, 358, 850, 858, 364, 936, 638,
];

/// An error of `BZ2_bzread()`. [`BzError::name`] is what `BZ2_bzerror()`
/// gives for it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BzError {
    /// `BZ_PARAM_ERROR`, a request of more bytes than fit in an `int`.
    Param,
    /// `BZ_DATA_ERROR`, damaged data or a check that failed.
    Data,
    /// `BZ_DATA_ERROR_MAGIC`, the file is not a bzip2 file.
    DataMagic,
    /// `BZ_IO_ERROR`, reading failed.
    Io,
    /// `BZ_UNEXPECTED_EOF`, the file ends before the stream does.
    UnexpectedEof,
}

impl BzError {
    /// The name from `bzerrorstrings` of bzlib.c.
    pub fn name(self) -> &'static str {
        match self {
            BzError::Param => "PARAM_ERROR",
            BzError::Data => "DATA_ERROR",
            BzError::DataMagic => "DATA_ERROR_MAGIC",
            BzError::Io => "IO_ERROR",
            BzError::UnexpectedEof => "UNEXPECTED_EOF",
        }
    }
}

/// Why `BZ2_decompress()` returns.
enum Stop {
    /// The input is used up, `BZ_OK` with a state other than the output.
    NeedInput,
    /// `BZ_STREAM_END`
    End,
    Fail(BzError),
}

const DATA_ERROR: Stop = Stop::Fail(BzError::Data);

/// `bsBuff` and `bsLive` of `DState`.
struct BitReader {
    buff: u64,
    live: u32,
}

/// The bits of one step of the decoder.
///
/// libbz2 keeps its place at every `GET_BITS` when the input runs out. Here
/// a step that runs out of input is given up and done again from its start
/// when there is more input, which uses the same input bytes at the same
/// time, because a byte is taken only when the bits at hand do not suffice.
/// A step changes the state only after its last bits.
struct Cursor<'a, 'b> {
    reader: &'a mut BitReader,
    input: &'a mut &'b [u8],
    used: u32,
}

impl<'a, 'b> Cursor<'a, 'b> {
    fn new(reader: &'a mut BitReader, input: &'a mut &'b [u8]) -> Self {
        Cursor {
            reader,
            input,
            used: 0,
        }
    }

    /// `GET_BITS`
    fn get(&mut self, n: u32) -> Result<u32, Stop> {
        while self.reader.live - self.used < n {
            let Some((&byte, rest)) = self.input.split_first() else {
                return Err(Stop::NeedInput);
            };
            *self.input = rest;
            self.reader.buff = (self.reader.buff << 8) | u64::from(byte);
            self.reader.live += 8;
        }
        self.used += n;
        let value = (self.reader.buff >> (self.reader.live - self.used)) & ((1 << n) - 1);
        Ok(value as u32)
    }

    /// Ends the step. Without it the bits stay for the next try.
    fn commit(self) {
        self.reader.live -= self.used;
    }
}

/// The steps of `BZ2_decompress()`, each with the `BZ_X_` states it covers.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// `BZ_X_MAGIC_1` to `BZ_X_MAGIC_4`
    Magic,
    /// `BZ_X_BLKHDR_1`
    BlockHeader,
    /// `BZ_X_BLKHDR_2` to `BZ_X_BLKHDR_6`
    BlockHeaderRest,
    /// `BZ_X_BCRC_1` to `BZ_X_BCRC_4`
    BlockCrc,
    /// `BZ_X_RANDBIT`, `BZ_X_ORIGPTR_1` to `BZ_X_ORIGPTR_3`
    OrigPtr,
    /// `BZ_X_MAPPING_1`
    Mapping1,
    /// `BZ_X_MAPPING_2`
    Mapping2,
    /// `BZ_X_SELECTOR_1`, `BZ_X_SELECTOR_2`
    Selectors,
    /// `BZ_X_SELECTOR_3`
    Selector,
    /// `BZ_X_CODING_1`
    CodingStart,
    /// `BZ_X_CODING_2`, `BZ_X_CODING_3`
    Coding,
    /// `BZ_X_MTF_1` to `BZ_X_MTF_6`
    Mtf,
    /// `BZ_X_ENDHDR_2` to `BZ_X_ENDHDR_6`
    EndHeader,
    /// `BZ_X_CCRC_1` to `BZ_X_CCRC_4`
    CombinedCrc,
    /// `BZ_X_OUTPUT`
    Output,
    /// `BZ_X_IDLE`
    Idle,
}

/// `DState` of bzlib_private.h.
///
/// The tables keep their contents from block to block as in libbz2, which
/// reads entries of an earlier block when a damaged block has codes that
/// its own tables do not cover.
struct Decoder {
    state: State,
    bits: BitReader,
    /// `tt`, the block and then the vector of the inverse transform.
    tt: Vec<u32>,
    stored_block_crc: u32,
    stored_combined_crc: u32,
    calculated_block_crc: u32,
    calculated_combined_crc: u32,
    block_randomised: bool,
    orig_ptr: usize,
    in_use16: [bool; 16],
    in_use: [bool; 256],
    n_in_use: usize,
    seq_to_unseq: [u8; 256],
    alpha_size: usize,
    n_groups: usize,
    n_selectors: usize,
    selector: Vec<u8>,
    selector_mtf: Vec<u8>,
    len: [[u8; MAX_ALPHA_SIZE]; N_GROUPS],
    limit: [[i32; MAX_ALPHA_SIZE]; N_GROUPS],
    base: [[i32; MAX_ALPHA_SIZE]; N_GROUPS],
    perm: [[i32; MAX_ALPHA_SIZE]; N_GROUPS],
    min_lens: [i32; N_GROUPS],
    /// The list of the move-to-front transform, `mtfa` with `mtfbase`.
    mtf: [u8; 256],
    unzftab: [i32; 256],
    /// Counters of the loops that a step goes on with.
    i: usize,
    t: usize,
    curr: i32,
    /// The state of `GET_MTF_VAL`. `sym_started` says that the selector of
    /// the symbol in work is chosen already.
    group_no: i32,
    group_pos: i32,
    g_sel: usize,
    sym_started: bool,
    /// A run of RUNA and RUNB symbols is being read, with its length so far
    /// in `es` and the weight of the next symbol in `n`.
    in_run: bool,
    es: i32,
    n: i32,
    nblock: usize,
    /// `save_nblock`, the length of the block that is given out.
    save_nblock: i32,
    nblock_used: i32,
    t_pos: u32,
    k0: u8,
    state_out_ch: u8,
    state_out_len: i32,
    r_n_to_go: i32,
    r_t_pos: usize,
}

impl Decoder {
    fn new() -> Box<Self> {
        Box::new(Decoder {
            state: State::Magic,
            bits: BitReader { buff: 0, live: 0 },
            tt: Vec::new(),
            stored_block_crc: 0,
            stored_combined_crc: 0,
            calculated_block_crc: 0,
            calculated_combined_crc: 0,
            block_randomised: false,
            orig_ptr: 0,
            in_use16: [false; 16],
            in_use: [false; 256],
            n_in_use: 0,
            seq_to_unseq: [0; 256],
            alpha_size: 0,
            n_groups: 0,
            n_selectors: 0,
            selector: vec![0; MAX_SELECTORS],
            selector_mtf: vec![0; MAX_SELECTORS],
            len: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            limit: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            base: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            perm: [[0; MAX_ALPHA_SIZE]; N_GROUPS],
            min_lens: [0; N_GROUPS],
            mtf: [0; 256],
            unzftab: [0; 256],
            i: 0,
            t: 0,
            curr: 0,
            group_no: 0,
            group_pos: 0,
            g_sel: 0,
            sym_started: false,
            in_run: false,
            es: 0,
            n: 0,
            nblock: 0,
            save_nblock: 0,
            nblock_used: 0,
            t_pos: 0,
            k0: 0,
            state_out_ch: 0,
            state_out_len: 0,
            r_n_to_go: 0,
            r_t_pos: 0,
        })
    }

    /// `BZ2_hbCreateDecodeTables()` of huffman.c for the group `t`.
    fn create_decode_tables(&mut self, t: usize) {
        let alpha_size = self.alpha_size;
        let length = &self.len[t];
        let mut min_len = 32;
        let mut max_len = 0;
        for &len in &length[..alpha_size] {
            max_len = max_len.max(usize::from(len));
            min_len = min_len.min(usize::from(len));
        }
        let limit = &mut self.limit[t];
        let base = &mut self.base[t];
        let perm = &mut self.perm[t];

        let mut pp = 0;
        for i in min_len..=max_len {
            for (j, &len) in length[..alpha_size].iter().enumerate() {
                if usize::from(len) == i {
                    perm[pp] = j as i32;
                    pp += 1;
                }
            }
        }
        base[..MAX_CODE_LEN].fill(0);
        for &len in &length[..alpha_size] {
            base[usize::from(len) + 1] += 1;
        }
        for i in 1..MAX_CODE_LEN {
            base[i] += base[i - 1];
        }
        limit[..MAX_CODE_LEN].fill(0);
        let mut vec: i32 = 0;
        for i in min_len..=max_len {
            vec = vec.wrapping_add(base[i + 1] - base[i]);
            limit[i] = vec.wrapping_sub(1);
            vec = vec.wrapping_shl(1);
        }
        for i in min_len + 1..=max_len {
            base[i] = limit[i - 1]
                .wrapping_add(1)
                .wrapping_shl(1)
                .wrapping_sub(base[i]);
        }
        self.min_lens[t] = min_len as i32;
    }

    /// `BZ_GET_FAST`. Nothing stands for a place outside the block.
    fn get_fast(&mut self) -> Option<u8> {
        let entry = *self.tt.get(self.t_pos as usize)?;
        self.t_pos = entry >> 8;
        Some(entry as u8)
    }

    /// `BZ_GET_FAST` with `BZ_RAND_UPD_MASK` and `BZ_RAND_MASK` for a
    /// randomised block.
    fn get_rand(&mut self) -> Option<u8> {
        let byte = self.get_fast()?;
        if self.r_n_to_go == 0 {
            self.r_n_to_go = i32::from(R_NUMS[self.r_t_pos]);
            self.r_t_pos = (self.r_t_pos + 1) % 512;
        }
        self.r_n_to_go -= 1;
        self.nblock_used += 1;
        Some(byte ^ u8::from(self.r_n_to_go == 1))
    }

    /// The end of the block in `BZ2_decompress()`, after the last symbol.
    /// Checks the block and sets up the inverse transform.
    fn finish_block(&mut self) -> Result<(), Stop> {
        let nblock = self.nblock;
        if self.orig_ptr >= nblock {
            return Err(DATA_ERROR);
        }
        let mut cftab = [0usize; 257];
        for i in 0..256 {
            let count = usize::try_from(self.unzftab[i]).map_err(|_| DATA_ERROR)?;
            cftab[i + 1] = cftab[i] + count;
            if count > nblock || cftab[i + 1] > nblock {
                return Err(DATA_ERROR);
            }
        }
        self.state_out_len = 0;
        self.state_out_ch = 0;
        self.calculated_block_crc = 0xffff_ffff;
        self.state = State::Output;

        // The vector of the inverse transform, in the high bits of `tt`.
        for i in 0..nblock {
            let at = &mut cftab[(self.tt[i] & 0xff) as usize];
            self.tt[*at] |= (i as u32) << 8;
            *at += 1;
        }
        self.t_pos = self.tt[self.orig_ptr] >> 8;
        self.nblock_used = 0;
        self.save_nblock = nblock as i32;
        let first = if self.block_randomised {
            self.r_n_to_go = 0;
            self.r_t_pos = 0;
            self.get_rand()
        } else {
            self.nblock_used += 1;
            self.get_fast()
        };
        self.k0 = first.ok_or(DATA_ERROR)?;
        Ok(())
    }

    /// `BZ2_decompress()`. Reads the headers and one block up to the point
    /// where its output can start. Returns without error when the block is
    /// ready, which is the state `Output`.
    fn decompress(&mut self, input: &mut &[u8]) -> Result<(), Stop> {
        loop {
            match self.state {
                State::Magic => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    for expected in *b"BZh" {
                        if cursor.get(8)? != u32::from(expected) {
                            return Err(Stop::Fail(BzError::DataMagic));
                        }
                    }
                    let level = cursor.get(8)?;
                    if !(0x31..=0x39).contains(&level) {
                        return Err(Stop::Fail(BzError::DataMagic));
                    }
                    cursor.commit();
                    self.tt = vec![0; 100_000 * (level as usize - 0x30)];
                    self.state = State::BlockHeader;
                }
                State::BlockHeader => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    let byte = cursor.get(8)?;
                    cursor.commit();
                    self.state = match byte {
                        0x17 => State::EndHeader,
                        0x31 => State::BlockHeaderRest,
                        _ => return Err(DATA_ERROR),
                    };
                }
                State::BlockHeaderRest => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    for expected in [0x41, 0x59, 0x26, 0x53, 0x59] {
                        if cursor.get(8)? != expected {
                            return Err(DATA_ERROR);
                        }
                    }
                    cursor.commit();
                    self.state = State::BlockCrc;
                }
                State::BlockCrc => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    self.stored_block_crc = cursor.get(32)?;
                    cursor.commit();
                    self.state = State::OrigPtr;
                }
                State::OrigPtr => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    self.block_randomised = cursor.get(1)? != 0;
                    self.orig_ptr = cursor.get(24)? as usize;
                    if self.orig_ptr > 10 + self.tt.len() {
                        return Err(DATA_ERROR);
                    }
                    cursor.commit();
                    self.state = State::Mapping1;
                }
                State::Mapping1 => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    let map = cursor.get(16)?;
                    cursor.commit();
                    for (i, used) in self.in_use16.iter_mut().enumerate() {
                        *used = map & (0x8000 >> i) != 0;
                    }
                    self.in_use = [false; 256];
                    self.i = 0;
                    self.state = State::Mapping2;
                }
                State::Mapping2 => {
                    while self.i < 16 {
                        if self.in_use16[self.i] {
                            let mut cursor = Cursor::new(&mut self.bits, input);
                            let map = cursor.get(16)?;
                            cursor.commit();
                            for j in 0..16 {
                                self.in_use[self.i * 16 + j] = map & (0x8000 >> j) != 0;
                            }
                        }
                        self.i += 1;
                    }
                    // `makeMaps_d()`
                    self.n_in_use = 0;
                    for byte in 0..256 {
                        if self.in_use[byte] {
                            self.seq_to_unseq[self.n_in_use] = byte as u8;
                            self.n_in_use += 1;
                        }
                    }
                    if self.n_in_use == 0 {
                        return Err(DATA_ERROR);
                    }
                    self.alpha_size = self.n_in_use + 2;
                    self.state = State::Selectors;
                }
                State::Selectors => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    let n_groups = cursor.get(3)? as usize;
                    if !(2..=N_GROUPS).contains(&n_groups) {
                        return Err(DATA_ERROR);
                    }
                    let n_selectors = cursor.get(15)? as usize;
                    if n_selectors < 1 {
                        return Err(DATA_ERROR);
                    }
                    cursor.commit();
                    self.n_groups = n_groups;
                    self.n_selectors = n_selectors;
                    self.i = 0;
                    self.state = State::Selector;
                }
                State::Selector => {
                    while self.i < self.n_selectors {
                        let mut cursor = Cursor::new(&mut self.bits, input);
                        let mut j = 0;
                        while cursor.get(1)? != 0 {
                            j += 1;
                            if j >= self.n_groups {
                                return Err(DATA_ERROR);
                            }
                        }
                        cursor.commit();
                        // More selectors than a stream can use are read and
                        // dropped.
                        if self.i < MAX_SELECTORS {
                            self.selector_mtf[self.i] = j as u8;
                        }
                        self.i += 1;
                    }
                    self.n_selectors = self.n_selectors.min(MAX_SELECTORS);
                    // Undo the move-to-front transform of the selectors.
                    let mut pos = [0u8, 1, 2, 3, 4, 5];
                    for i in 0..self.n_selectors {
                        let v = usize::from(self.selector_mtf[i]);
                        pos[..=v].rotate_right(1);
                        self.selector[i] = pos[0];
                    }
                    self.t = 0;
                    self.state = State::CodingStart;
                }
                State::CodingStart => {
                    if self.t < self.n_groups {
                        let mut cursor = Cursor::new(&mut self.bits, input);
                        self.curr = cursor.get(5)? as i32;
                        cursor.commit();
                        self.i = 0;
                        self.state = State::Coding;
                        continue;
                    }
                    for t in 0..self.n_groups {
                        self.create_decode_tables(t);
                    }
                    self.group_no = -1;
                    self.group_pos = 0;
                    self.sym_started = false;
                    self.in_run = false;
                    self.unzftab = [0; 256];
                    for (i, entry) in self.mtf.iter_mut().enumerate() {
                        *entry = i as u8;
                    }
                    self.nblock = 0;
                    self.state = State::Mtf;
                }
                State::Coding => {
                    while self.i < self.alpha_size {
                        // One step changes the length by one, or ends it.
                        loop {
                            if !(1..=20).contains(&self.curr) {
                                return Err(DATA_ERROR);
                            }
                            let mut cursor = Cursor::new(&mut self.bits, input);
                            if cursor.get(1)? == 0 {
                                cursor.commit();
                                break;
                            }
                            let down = cursor.get(1)? != 0;
                            cursor.commit();
                            self.curr += if down { -1 } else { 1 };
                        }
                        self.len[self.t][self.i] = self.curr as u8;
                        self.i += 1;
                    }
                    self.t += 1;
                    self.state = State::CodingStart;
                }
                State::Mtf => {
                    self.read_block(input)?;
                    self.finish_block()?;
                    return Ok(());
                }
                State::EndHeader => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    for expected in [0x72, 0x45, 0x38, 0x50, 0x90] {
                        if cursor.get(8)? != expected {
                            return Err(DATA_ERROR);
                        }
                    }
                    cursor.commit();
                    self.state = State::CombinedCrc;
                }
                State::CombinedCrc => {
                    let mut cursor = Cursor::new(&mut self.bits, input);
                    self.stored_combined_crc = cursor.get(32)?;
                    cursor.commit();
                    self.state = State::Idle;
                    return Err(Stop::End);
                }
                State::Output | State::Idle => return Ok(()),
            }
        }
    }

    /// The loop over the symbols of a block in `BZ2_decompress()`, up to
    /// the symbol that ends the block.
    fn read_block(&mut self, input: &mut &[u8]) -> Result<(), Stop> {
        let eob = self.n_in_use as i32 + 1;
        loop {
            // `GET_MTF_VAL`. The selector changes every 50 symbols.
            if !self.sym_started {
                if self.group_pos == 0 {
                    self.group_no += 1;
                    if self.group_no >= self.n_selectors as i32 {
                        return Err(DATA_ERROR);
                    }
                    self.group_pos = G_SIZE;
                    self.g_sel = usize::from(self.selector[self.group_no as usize]);
                }
                self.group_pos -= 1;
                self.sym_started = true;
            }
            let limit = &self.limit[self.g_sel];
            let mut cursor = Cursor::new(&mut self.bits, input);
            let mut zn = self.min_lens[self.g_sel];
            let mut zvec = cursor.get(zn as u32)? as i32;
            loop {
                if zn > 20 {
                    return Err(DATA_ERROR);
                }
                if zvec <= limit[zn as usize] {
                    break;
                }
                zn += 1;
                zvec = (zvec << 1) | cursor.get(1)? as i32;
            }
            cursor.commit();
            self.sym_started = false;
            let index = zvec.wrapping_sub(self.base[self.g_sel][zn as usize]);
            if !(0..MAX_ALPHA_SIZE as i32).contains(&index) {
                return Err(DATA_ERROR);
            }
            let next_sym = self.perm[self.g_sel][index as usize];

            if next_sym == RUNA || next_sym == RUNB {
                // A run of the byte at the front of the list. Its length is
                // written with the digits RUNA and RUNB.
                if !self.in_run {
                    self.in_run = true;
                    self.es = -1;
                    self.n = 1;
                }
                if self.n >= 2 * 1024 * 1024 {
                    return Err(DATA_ERROR);
                }
                self.es += (next_sym + 1) * self.n;
                self.n *= 2;
                continue;
            }
            if self.in_run {
                self.in_run = false;
                let count = self.es as usize + 1;
                let byte = self.seq_to_unseq[usize::from(self.mtf[0])];
                self.unzftab[usize::from(byte)] += count as i32;
                if count > self.tt.len() - self.nblock {
                    return Err(DATA_ERROR);
                }
                self.tt[self.nblock..self.nblock + count].fill(u32::from(byte));
                self.nblock += count;
            }
            if next_sym == eob {
                return Ok(());
            }
            if self.nblock >= self.tt.len() {
                return Err(DATA_ERROR);
            }
            // A symbol past the list can come only from a table entry of
            // an earlier block, where libbz2 reads outside its array.
            let nn = usize::try_from(next_sym - 1).map_err(|_| DATA_ERROR)?;
            if nn >= 256 {
                return Err(DATA_ERROR);
            }
            let front = self.mtf[nn];
            self.mtf.copy_within(0..nn, 1);
            self.mtf[0] = front;
            let byte = self.seq_to_unseq[usize::from(front)];
            self.unzftab[usize::from(byte)] += 1;
            self.tt[self.nblock] = u32::from(byte);
            self.nblock += 1;
        }
    }

    /// `unRLE_obuf_to_output_FAST()` for a block that is not randomised.
    /// Undoes the first run-length coding into `out` from `put` on. Returns
    /// true for damaged data.
    ///
    /// The two variants differ in the call in which they see that a run
    /// reads past the end of the block, so both are kept.
    fn unrle_fast(&mut self, out: &mut [u8], put: &mut usize) -> bool {
        /// Where the loop of the original goes on.
        enum Go {
            /// The start of the loop, with a run to finish.
            Run,
            /// The label `s_state_out_len_eq_one`, one byte to write.
            One,
            /// The start of a new run.
            New,
        }

        let mut crc = self.calculated_block_crc;
        let mut out_ch = self.state_out_ch;
        let mut out_len = self.state_out_len;
        let mut used = self.nblock_used;
        let mut k0 = self.k0;
        let mut t_pos = self.t_pos;
        let mut at = *put;
        let end = self.save_nblock + 1;
        let tt = &self.tt;

        macro_rules! get {
            () => {{
                let Some(&entry) = tt.get(t_pos as usize) else {
                    return true;
                };
                t_pos = entry >> 8;
                used += 1;
                entry as u8
            }};
        }
        macro_rules! emit {
            () => {
                out[at] = out_ch;
                at += 1;
                crc = (crc << 8) ^ CRC_TABLE[((crc >> 24) as u8 ^ out_ch) as usize];
            };
        }

        let mut go = Go::Run;
        'done: loop {
            match go {
                Go::Run => {
                    if out_len == 0 {
                        go = Go::New;
                        continue;
                    }
                    loop {
                        if at == out.len() {
                            break 'done;
                        }
                        if out_len == 1 {
                            break;
                        }
                        emit!();
                        out_len -= 1;
                    }
                    go = Go::One;
                }
                Go::One => {
                    if at == out.len() {
                        out_len = 1;
                        break;
                    }
                    emit!();
                    go = Go::New;
                }
                Go::New => {
                    if used > end {
                        return true;
                    }
                    if used == end {
                        out_len = 0;
                        break;
                    }
                    out_ch = k0;
                    let mut k1 = get!();
                    if k1 != k0 {
                        k0 = k1;
                        go = Go::One;
                        continue;
                    }
                    if used == end {
                        go = Go::One;
                        continue;
                    }
                    go = Go::Run;
                    out_len = 2;
                    k1 = get!();
                    if used == end {
                        continue;
                    }
                    if k1 != k0 {
                        k0 = k1;
                        continue;
                    }
                    out_len = 3;
                    k1 = get!();
                    if used == end {
                        continue;
                    }
                    if k1 != k0 {
                        k0 = k1;
                        continue;
                    }
                    k1 = get!();
                    out_len = i32::from(k1) + 4;
                    k0 = get!();
                }
            }
        }

        self.calculated_block_crc = crc;
        self.state_out_ch = out_ch;
        self.state_out_len = out_len;
        self.nblock_used = used;
        self.k0 = k0;
        self.t_pos = t_pos;
        *put = at;
        false
    }

    /// `unRLE_obuf_to_output_FAST()` for a randomised block.
    fn unrle_randomised(&mut self, out: &mut [u8], put: &mut usize) -> bool {
        let end = self.save_nblock + 1;
        loop {
            // Finish the run in work.
            loop {
                if *put == out.len() {
                    return false;
                }
                if self.state_out_len == 0 {
                    break;
                }
                out[*put] = self.state_out_ch;
                *put += 1;
                let crc = self.calculated_block_crc;
                self.calculated_block_crc =
                    (crc << 8) ^ CRC_TABLE[((crc >> 24) as u8 ^ self.state_out_ch) as usize];
                self.state_out_len -= 1;
            }
            if self.nblock_used == end {
                return false;
            }
            if self.nblock_used > end {
                return true;
            }
            self.state_out_ch = self.k0;
            for len in 1..=3 {
                self.state_out_len = len;
                let Some(k1) = self.get_rand() else {
                    return true;
                };
                if self.nblock_used == end {
                    break;
                }
                if k1 != self.k0 {
                    self.k0 = k1;
                    break;
                }
                if len == 3 {
                    // Four equal bytes are followed by a count of more.
                    let Some(count) = self.get_rand() else {
                        return true;
                    };
                    self.state_out_len = i32::from(count) + 4;
                    let Some(k0) = self.get_rand() else {
                        return true;
                    };
                    self.k0 = k0;
                }
            }
        }
    }

    /// `BZ2_bzDecompress()`. Returns true at the end of the stream.
    ///
    /// When a block ends, the next one is decoded at once, also when `out`
    /// is full, so an error in it comes out in the same call.
    fn run(&mut self, input: &mut &[u8], out: &mut [u8], put: &mut usize) -> Result<bool, BzError> {
        loop {
            if self.state == State::Output {
                let corrupt = if self.block_randomised {
                    self.unrle_randomised(out, put)
                } else {
                    self.unrle_fast(out, put)
                };
                if corrupt {
                    return Err(BzError::Data);
                }
                if self.nblock_used != self.save_nblock + 1 || self.state_out_len != 0 {
                    return Ok(false);
                }
                if !self.calculated_block_crc != self.stored_block_crc {
                    return Err(BzError::Data);
                }
                self.calculated_combined_crc =
                    self.calculated_combined_crc.rotate_left(1) ^ !self.calculated_block_crc;
                self.state = State::BlockHeader;
            }
            match self.decompress(input) {
                Ok(()) => {}
                Err(Stop::NeedInput) => return Ok(false),
                Err(Stop::Fail(error)) => return Err(error),
                Err(Stop::End) => {
                    if self.calculated_combined_crc != self.stored_combined_crc {
                        return Err(BzError::Data);
                    }
                    return Ok(true);
                }
            }
        }
    }
}

/// A file opened with `BZ2_bzopen(path, "rb")`.
pub struct BzReader<R> {
    src: R,
    /// A byte that the test for the end of the file has read, `myfeof()`.
    peeked: Option<u8>,
    src_eof: bool,
    /// `ferror()`
    src_failed: bool,
    /// `bzf->buf`, with `strm.next_in` and `strm.avail_in`.
    buf: Vec<u8>,
    buf_next: usize,
    buf_len: usize,
    /// `bzf->lastErr` for an error.
    error: Option<BzError>,
    /// `bzf->lastErr` is `BZ_STREAM_END`.
    ended: bool,
    decoder: Box<Decoder>,
}

impl<R: Read> BzReader<R> {
    pub fn new(src: R) -> Self {
        BzReader {
            src,
            peeked: None,
            src_eof: false,
            src_failed: false,
            buf: vec![0; MAX_UNUSED],
            buf_next: 0,
            buf_len: 0,
            error: None,
            ended: false,
            decoder: Decoder::new(),
        }
    }

    /// One `read()` of the input into the buffer from `from` on. Nothing
    /// at the end and after an error.
    fn read_src(&mut self, from: usize) -> usize {
        loop {
            match self.src.read(&mut self.buf[from..]) {
                Ok(0) => self.src_eof = true,
                Ok(n) => return n,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => self.src_failed = true,
            }
            return 0;
        }
    }

    /// `myfeof()`. Reads one byte ahead to see the end of the file.
    fn at_eof(&mut self) -> bool {
        if self.peeked.is_some() {
            return false;
        }
        let mut byte = [0];
        while !self.src_eof && !self.src_failed {
            match self.src.read(&mut byte) {
                Ok(0) => self.src_eof = true,
                Ok(_) => {
                    self.peeked = Some(byte[0]);
                    return false;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => self.src_failed = true,
            }
        }
        true
    }

    /// `fread()` of a full buffer.
    fn fill(&mut self) {
        let mut have = 0;
        if let Some(byte) = self.peeked.take() {
            self.buf[0] = byte;
            have = 1;
        }
        while have < MAX_UNUSED && !self.src_eof && !self.src_failed {
            have += self.read_src(have);
        }
        self.buf_next = 0;
        self.buf_len = have;
    }

    /// `BZ2_bzRead()`
    fn read_stream(&mut self, out: &mut [u8]) -> Result<usize, BzError> {
        if i32::try_from(out.len()).is_err() {
            return Err(BzError::Param);
        }
        if out.is_empty() {
            return Ok(0);
        }
        let mut put = 0;
        loop {
            if self.src_failed {
                return Err(BzError::Io);
            }
            if self.buf_len == 0 && !self.at_eof() {
                self.fill();
                if self.src_failed {
                    return Err(BzError::Io);
                }
            }
            let mut input = &self.buf[self.buf_next..self.buf_next + self.buf_len];
            let ended = self.decoder.run(&mut input, out, &mut put)?;
            self.buf_next += self.buf_len - input.len();
            self.buf_len = input.len();
            if ended {
                self.ended = true;
                return Ok(put);
            }
            if self.at_eof() && self.buf_len == 0 && put < out.len() {
                return Err(BzError::UnexpectedEof);
            }
            if put == out.len() {
                return Ok(put);
            }
        }
    }

    /// `BZ2_bzread()`. Fills `buf` and returns the number of bytes, which
    /// is less than the length of `buf` only at the end of the stream.
    /// `Err` stands for the return value -1 and has what `BZ2_bzerror()`
    /// gives then. A read after an error fails in the same way.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, BzError> {
        if self.ended {
            return Ok(0);
        }
        if let Some(error) = self.error {
            return Err(error);
        }
        let result = self.read_stream(buf);
        if let Err(error) = result {
            // A request that is too large leaves the stream as it was.
            if error != BzError::Param {
                self.error = Some(error);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORDS: [&str; 16] = [
        "alpha", "beta", "gamma", "delta", "pcre", "grep", "zlib", "bzip", "x", "yy", "zzz",
        "line", "The", "quick", "brown", "fox",
    ];

    /// The text of the files in `tests/data`. They are made with the bz2
    /// module of Python from lines of these words: `text9.bz2` at the level
    /// 9, `blocks1.bz2` with two blocks at the level 1, `streams.bz2` with
    /// two streams, `runs.bz2` with runs of equal bytes, `randomised.bz2`
    /// with the randomised bit set by hand and the checks fitted.
    fn sample_text(lines: usize, seed: u32) -> Vec<u8> {
        let mut state = seed;
        let mut next = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as usize
        };
        let mut text = Vec::new();
        for _ in 0..lines {
            let count = 1 + next() % 7;
            for word in 0..count {
                text.extend_from_slice(WORDS[next() % 16].as_bytes());
                text.push(if word + 1 == count { b'\n' } else { b' ' });
            }
        }
        text
    }

    /// Lines of one letter each, with the lengths where the run-length
    /// coding of bzip2 changes.
    fn runs_text() -> Vec<u8> {
        let lengths = [
            1, 2, 3, 4, 5, 6, 250, 254, 255, 256, 257, 258, 259, 260, 261, 1000, 4, 4, 4, 3, 3, 4,
        ];
        let mut text = Vec::new();
        for (i, length) in lengths.into_iter().enumerate() {
            text.extend(std::iter::repeat_n(b'A' + (i % 20) as u8, length));
            text.push(b'\n');
        }
        text
    }

    fn file(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name);
        std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// A file of the tests of the original.
    fn upstream(name: &str) -> Vec<u8> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .find(|dir| dir.join("upstream/testdata").is_dir())
            .expect("upstream/testdata is missing, clone the original");
        std::fs::read(root.join("upstream/testdata").join(name)).expect(name)
    }

    /// Reads with requests of `size` bytes up to the end or to a failure.
    fn read_all<R: Read>(src: R, size: usize) -> (Vec<u8>, Option<BzError>) {
        let mut reader = BzReader::new(src);
        let mut data = Vec::new();
        let mut buf = vec![0; size];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => return (data, None),
                Ok(n) => data.extend_from_slice(&buf[..n]),
                Err(error) => {
                    // A failure stays.
                    assert_eq!(reader.read(&mut buf), Err(error));
                    return (data, Some(error));
                }
            }
        }
    }

    /// Input that comes a few bytes at a time and may fail at its end.
    struct Slow<'a> {
        data: &'a [u8],
        step: usize,
        fail: bool,
    }

    impl Read for Slow<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.data.is_empty() && self.fail {
                return Err(std::io::Error::other("broken"));
            }
            let n = self.step.min(buf.len()).min(self.data.len());
            buf[..n].copy_from_slice(&self.data[..n]);
            self.data = &self.data[n..];
            Ok(n)
        }
    }

    const SIZES: [usize; 7] = [1, 7, 4096, 5000, 20480, 61440, 1_000_000];

    /// The lines that RunGrepTest finds with 'one|two', and its "RC=0".
    fn grep_one_two(text: &[u8]) -> Vec<u8> {
        let mut output: Vec<u8> = text
            .split_inclusive(|&byte| byte == b'\n')
            .filter(|line| line.windows(3).any(|word| word == b"one" || word == b"two"))
            .flatten()
            .copied()
            .collect();
        output.extend_from_slice(b"RC=0\n");
        output
    }

    #[test]
    fn crc_of_the_check_string() {
        let crc = b"123456789".iter().fold(0xffff_ffff_u32, |crc, &byte| {
            (crc << 8) ^ CRC_TABLE[((crc >> 24) as u8 ^ byte) as usize]
        });
        assert_eq!(!crc, 0xfc89_1918);
    }

    #[test]
    fn names_of_the_errors() {
        let names = [
            (BzError::Param, "PARAM_ERROR"),
            (BzError::Data, "DATA_ERROR"),
            (BzError::DataMagic, "DATA_ERROR_MAGIC"),
            (BzError::Io, "IO_ERROR"),
            (BzError::UnexpectedEof, "UNEXPECTED_EOF"),
        ];
        for (error, name) in names {
            assert_eq!(error.name(), name);
        }
    }

    #[test]
    fn files_of_every_kind() {
        let cases = [
            ("text9.bz2", sample_text(400, 1)),
            ("blocks1.bz2", sample_text(60, 6).repeat(150)),
            ("runs.bz2", runs_text()),
        ];
        for (name, text) in cases {
            let file = file(name);
            for size in SIZES {
                let (data, error) = read_all(&file[..], size);
                assert_eq!(error, None, "{name} by {size}");
                assert!(data == text, "{name} by {size}");
            }
            let src = Slow {
                data: &file,
                step: 3,
                fail: false,
            };
            assert!(read_all(src, 20480) == (text, None), "{name}");
        }
    }

    #[test]
    fn files_of_the_original() {
        let (text, error) = read_all(&upstream("grepinputC.bz2")[..], 61440);
        assert_eq!(error, None);
        let mut output = grep_one_two(&text);
        // The second file is a plain one with the name of a bzip2 file.
        let plain = upstream("grepnot.bz2");
        assert_eq!(
            read_all(&plain[..], 61440),
            (Vec::new(), Some(BzError::DataMagic))
        );
        output.extend(grep_one_two(&plain));
        assert_eq!(output, upstream("grepoutputCbz2"));
    }

    #[test]
    fn only_the_first_stream_is_read() {
        let file = file("streams.bz2");
        let text = sample_text(50, 3);
        for size in SIZES {
            assert!(
                read_all(&file[..], size) == (text.clone(), None),
                "by {size}"
            );
        }
        let junk = [&self::file("text9.bz2")[..], b"junk"].concat();
        assert!(read_all(&junk[..], 100) == (sample_text(400, 1), None));
    }

    #[test]
    fn randomised_block() {
        let mut text = sample_text(40, 7);
        // The first number of the table is 619, so the byte 617 changes,
        // and the text ends before the next one.
        text[617] ^= 1;
        for size in [1, 100, 61440] {
            assert!(read_all(&file("randomised.bz2")[..], size) == (text.clone(), None));
        }
    }

    #[test]
    fn file_that_is_not_bzip2() {
        let cases: [&[u8]; 7] = [
            b"plain\ntext\n",
            b"B\n",
            b"BZ\n",
            b"BZh0 no such level\n",
            b"BZhA\n",
            b"AZh9",
            b"\x1f\x8b\x08\x00",
        ];
        for plain in cases {
            for size in [1, 61440] {
                assert_eq!(
                    read_all(plain, size),
                    (Vec::new(), Some(BzError::DataMagic))
                );
            }
        }
    }

    #[test]
    fn early_end() {
        let file = file("blocks1.bz2");
        let text = sample_text(60, 6).repeat(150);
        for cut in [0, 1, 2, 3, 4, 5, 14, 100, 1000, file.len() - 1] {
            // One request for all: a read that fails gives nothing.
            assert_eq!(
                read_all(&file[..cut], 1_000_000),
                (Vec::new(), Some(BzError::UnexpectedEof)),
                "cut {cut}"
            );
        }
        // With small requests the reads before the failing one give data.
        // Without its last bytes the stream has all its blocks, and the
        // read that would end the text fails.
        let (data, error) = read_all(&file[..file.len() - 1], 4096);
        assert_eq!(error, Some(BzError::UnexpectedEof));
        assert_eq!(data.len(), text.len() / 4096 * 4096);
        assert!(data[..] == text[..data.len()]);
    }

    #[test]
    fn damage() {
        let file = file("text9.bz2");
        let text = sample_text(400, 1);
        // The check of the block, a byte of its data, the check of the
        // stream.
        let last = file.len() - 1;
        for (at, bit) in [(10, 0x04), (file.len() / 2, 0x04), (last, 0x80)] {
            let mut damaged = file.clone();
            damaged[at] ^= bit;
            assert_eq!(
                read_all(&damaged[..], 61440),
                (Vec::new(), Some(BzError::Data)),
                "at {at}"
            );
        }
        // The checks fail in the read that ends the block, which gives
        // nothing. The text before that read is out already.
        for (at, bit) in [(10, 0x04), (last, 0x80)] {
            let mut damaged = file.clone();
            damaged[at] ^= bit;
            for size in [1, 100, text.len() / 4, text.len()] {
                let (data, error) = read_all(&damaged[..], size);
                assert_eq!(error, Some(BzError::Data));
                assert_eq!(data.len(), (text.len() - 1) / size * size, "by {size}");
                assert!(data[..] == text[..data.len()]);
            }
        }
    }

    #[test]
    fn damage_in_a_later_block() {
        let file = file("blocks1.bz2");
        let text = sample_text(60, 6).repeat(150);
        let mut damaged = file.clone();
        let at = file.len() - 40;
        damaged[at] ^= 0x10;
        let (data, error) = read_all(&damaged[..], 4096);
        assert_eq!(error, Some(BzError::Data));
        assert_eq!(data.len() % 4096, 0);
        // The first block is whole.
        assert!(data.len() >= 90_000 && data.len() < text.len());
        assert!(data[..90_000] == text[..90_000]);
    }

    #[test]
    fn random_damage_ends_in_data_or_a_failure() {
        let mut state = 7u32;
        let mut next = |below: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 8) as usize % below
        };
        for name in ["text9.bz2", "blocks1.bz2", "runs.bz2", "randomised.bz2"] {
            let file = file(name);
            for _ in 0..150 {
                let mut damaged = file.clone();
                for _ in 0..1 + next(3) {
                    let at = next(damaged.len());
                    damaged[at] ^= 1 << next(8);
                }
                damaged.truncate(damaged.len() - next(2) * next(damaged.len()));
                let (data, _) = read_all(&damaged[..], 1 + next(40000));
                assert!(data.len() < 10_000_000);
            }
        }
    }

    #[test]
    fn failure_of_the_input() {
        let file = file("text9.bz2");
        for cut in [3, 700] {
            let src = Slow {
                data: &file[..cut],
                step: 512,
                fail: true,
            };
            assert_eq!(read_all(src, 61440), (Vec::new(), Some(BzError::Io)));
        }
        // The test for the end of the file takes a failure for the end, as
        // `fgetc()` returns EOF for both.
        let src = Slow {
            data: &[],
            step: 512,
            fail: true,
        };
        assert_eq!(
            read_all(src, 61440),
            (Vec::new(), Some(BzError::UnexpectedEof))
        );
    }
}
