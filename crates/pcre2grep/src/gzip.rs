//! Reading of `.gz` files without zlib, the way `gzread()` of zlib 1.4 reads
//! them for pcre2grep.c (`gzopen()`, `gzread()` in `fill_buffer()`,
//! `gzerror()`).
//!
//! pcre2grep prints what `gzread()` gives it, so the port follows gzread.c
//! and inflate.c state by state. The sizes of the buffers, the points where
//! the decoder stops for input or for room, and the call in which an error
//! comes out all decide which lines of a damaged file are printed.
//!
//! - A file that does not start with a gzip header is read as it is.
//! - Members that follow each other are read as one file. Bytes after the
//!   last member that are no member are ignored.
//! - A file that ends too early gives its data and then the end of the file.
//!   zlib marks that with `Z_BUF_ERROR`, which `gzread()` does not report.
//! - Damaged data gives the bytes before the damage first. The read after
//!   them fails, as `gzread()` returns -1. pcre2grep stops reading after a
//!   read that is not full, so it reports the damage only when the bytes
//!   before it end with a full read.
//!
//! The format is RFC 1951 (deflate) and RFC 1952 (gzip).

// This file is an altered version of inflate.c and gzread.c of zlib by
// Jean-loup Gailly and Mark Adler, ported to Rust. The licence of zlib is
// in LICENCE-zlib.md beside Cargo.toml.

use std::io::Read;

/// `GZBUFSIZE` of gzguts.h, the size of the input buffer. The output buffer
/// is twice as large.
const GZBUFSIZE: usize = 8192;

/// The window of deflate, `1 << 15`.
const WSIZE: usize = 32768;

/// `ENOUGH_LENS` and `ENOUGH_DISTS` of inftrees.h, the room for the tables
/// of the literal/length code and of the distance code.
const ENOUGH_LENS: usize = 852;
const ENOUGH_DISTS: usize = 592;

/// The tables of CRC-32 of RFC 1952 for eight bytes at a time.
const CRC_TABLE: [[u32; 256]; 8] = {
    let mut table = [[0u32; 256]; 8];
    let mut n = 0;
    while n < 256 {
        let mut c = n as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 {
                0xedb8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
            k += 1;
        }
        table[0][n] = c;
        n += 1;
    }
    let mut k = 1;
    while k < 8 {
        let mut n = 0;
        while n < 256 {
            let c = table[k - 1][n];
            table[k][n] = table[0][(c & 0xff) as usize] ^ (c >> 8);
            n += 1;
        }
        k += 1;
    }
    table
};

/// `crc32()` of zlib.
fn crc32(crc: u32, data: &[u8]) -> u32 {
    let mut crc = !crc;
    let (chunks, rest) = data.as_chunks::<8>();
    for c in chunks {
        let low = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) ^ crc;
        let high = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
        crc = CRC_TABLE[7][(low & 0xff) as usize]
            ^ CRC_TABLE[6][((low >> 8) & 0xff) as usize]
            ^ CRC_TABLE[5][((low >> 16) & 0xff) as usize]
            ^ CRC_TABLE[4][(low >> 24) as usize]
            ^ CRC_TABLE[3][(high & 0xff) as usize]
            ^ CRC_TABLE[2][((high >> 8) & 0xff) as usize]
            ^ CRC_TABLE[1][((high >> 16) & 0xff) as usize]
            ^ CRC_TABLE[0][(high >> 24) as usize];
    }
    for &byte in rest {
        crc = CRC_TABLE[0][((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

/// An entry of a decoding table, `code` of inftrees.h.
///
/// `op` is 0 for a literal, has bit 4 set for a length or a distance with
/// `op & 15` extra bits, bit 5 for the end of a block and bit 6 for a code
/// that is not valid. Another value below 16 is the number of index bits of
/// a second table that starts at `val`.
#[derive(Clone, Copy, Default)]
struct Code {
    op: u8,
    bits: u8,
    val: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CodeType {
    Codes,
    Lens,
    Dists,
}

/// `inflate_table()` of inftrees.c. Builds the decoding tables of one code
/// from the lengths of its symbols and returns the number of entries used,
/// or nothing when the set of lengths is over-subscribed or incomplete.
///
/// The tables are those of zlib because the number of bits that the decoder
/// asks for before it knows a symbol decides where it stops for input.
fn inflate_table(
    kind: CodeType,
    lens: &[u16],
    table: &mut [Code],
    bits: &mut u32,
    work: &mut [u16; 288],
) -> Option<usize> {
    const MAXBITS: usize = 15;
    const LBASE: [u16; 31] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258, 0, 0,
    ];
    const LEXT: [u16; 31] = [
        16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 18, 18, 18, 18, 19, 19, 19, 19, 20, 20, 20,
        20, 21, 21, 21, 21, 16, 71, 77,
    ];
    const DBASE: [u16; 32] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577, 0, 0,
    ];
    const DEXT: [u16; 32] = [
        16, 16, 16, 16, 17, 17, 18, 18, 19, 19, 20, 20, 21, 21, 22, 22, 23, 23, 24, 24, 25, 25, 26,
        26, 27, 27, 28, 28, 29, 29, 64, 64,
    ];
    let invalid = Code {
        op: 64,
        bits: 1,
        val: 0,
    };

    let mut count = [0u16; MAXBITS + 1];
    for &len in lens {
        count[usize::from(len)] += 1;
    }

    // Bound the code lengths and force the root to be within them.
    let mut root = *bits as usize;
    let mut max = MAXBITS;
    while max >= 1 && count[max] == 0 {
        max -= 1;
    }
    root = root.min(max);
    if max == 0 {
        // No symbols at all. The table makes the decoder report an error
        // when the code is used.
        table[0] = invalid;
        table[1] = invalid;
        *bits = 1;
        return Some(2);
    }
    let mut min = 1;
    while min < max && count[min] == 0 {
        min += 1;
    }
    root = root.max(min);

    // An over-subscribed set is refused, an incomplete one too, except for
    // one code of one bit.
    let mut left: i32 = 1;
    for &n in &count[1..] {
        left = (left << 1) - i32::from(n);
        if left < 0 {
            return None;
        }
    }
    if left > 0 && (kind == CodeType::Codes || max != 1) {
        return None;
    }

    // Sort the symbols by length, by symbol order within each length.
    let mut offs = [0u16; MAXBITS + 2];
    for len in 1..MAXBITS {
        offs[len + 1] = offs[len] + count[len];
    }
    for (sym, &len) in lens.iter().enumerate() {
        if len != 0 {
            let at = &mut offs[usize::from(len)];
            work[usize::from(*at)] = sym as u16;
            *at += 1;
        }
    }

    let (base, extra, first_match): (&[u16], &[u16], usize) = match kind {
        CodeType::Codes => (&[], &[], 20),
        CodeType::Lens => (&LBASE, &LEXT, 257),
        CodeType::Dists => (&DBASE, &DEXT, 0),
    };

    let mut huff = 0usize; // the code, bits reversed
    let mut sym = 0usize;
    let mut len = min;
    let mut next = 0usize; // start of the table being filled
    let mut curr = root; // index bits of that table
    let mut drop = 0usize; // code bits that the root table has used
    let mut low = usize::MAX; // root entry of the current second table
    let mut used = 1usize << root;
    let mask = used - 1;
    if used > table.len() {
        return None;
    }

    loop {
        let symbol = usize::from(work[sym]);
        let here = if symbol + 1 < first_match {
            Code {
                op: 0,
                bits: (len - drop) as u8,
                val: symbol as u16,
            }
        } else if symbol >= first_match {
            Code {
                op: extra[symbol - first_match] as u8,
                bits: (len - drop) as u8,
                val: base[symbol - first_match],
            }
        } else {
            Code {
                op: 32 + 64, // end of block
                bits: (len - drop) as u8,
                val: 0,
            }
        };

        // Replicate for the indices whose low bits equal the code.
        let incr = 1usize << (len - drop);
        let mut fill = 1usize << curr;
        let table_size = fill;
        loop {
            fill -= incr;
            table[next + (huff >> drop) + fill] = here;
            if fill == 0 {
                break;
            }
        }

        // Increment the reversed code.
        let mut incr = 1usize << (len - 1);
        while huff & incr != 0 {
            incr >>= 1;
        }
        if incr != 0 {
            huff &= incr - 1;
            huff += incr;
        } else {
            huff = 0;
        }

        sym += 1;
        count[len] -= 1;
        if count[len] == 0 {
            if len == max {
                break;
            }
            len = usize::from(lens[usize::from(work[sym])]);
        }

        // Start a second table when the code is longer than the root.
        if len > root && (huff & mask) != low {
            if drop == 0 {
                drop = root;
            }
            next += table_size;
            curr = len - drop;
            let mut left = 1i32 << curr;
            while curr + drop < max {
                left -= i32::from(count[curr + drop]);
                if left <= 0 {
                    break;
                }
                curr += 1;
                left <<= 1;
            }
            used += 1usize << curr;
            if used > table.len() {
                return None;
            }
            low = huff & mask;
            table[low] = Code {
                op: curr as u8,
                bits: root as u8,
                val: next as u16,
            };
        }
    }

    // An incomplete code has one entry left, which is not a valid code.
    if huff != 0 {
        table[next + huff] = Code {
            op: 64,
            bits: (len - drop) as u8,
            val: 0,
        };
    }
    *bits = root as u32;
    Some(used)
}

/// The states of `inflate()` that reading of a gzip member goes through.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Head,
    Flags,
    Time,
    Os,
    ExLen,
    Extra,
    Name,
    Comment,
    HCrc,
    Type,
    Stored,
    Copy,
    Table,
    LenLens,
    CodeLens,
    Len,
    LenExt,
    Dist,
    DistExt,
    Match,
    Lit,
    Check,
    Length,
    Done,
    Bad,
}

/// What a call of `inflate()` returns.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Status {
    /// `Z_OK`
    Ok,
    /// `Z_STREAM_END`
    StreamEnd,
    /// `Z_DATA_ERROR`
    DataError,
    /// `Z_BUF_ERROR`
    BufError,
}

/// `struct inflate_state` of inflate.h for a gzip member.
struct Inflate {
    mode: Mode,
    /// The current block is the last one.
    last: bool,
    /// The method and the flags of the gzip header.
    flags: u32,
    /// The CRC-32 of the header, then of the output.
    check: u32,
    /// The length of the output of the member.
    total: u64,
    hold: u64,
    bits: u32,
    /// A length of a stored block, of the extra field or of a match, or a
    /// literal.
    length: usize,
    /// The distance of a match.
    offset: usize,
    /// Extra bits still to read.
    extra: u32,
    /// The last output bytes of earlier calls, a ring.
    window: Vec<u8>,
    whave: usize,
    wnext: usize,
    ncode: usize,
    nlen: usize,
    ndist: usize,
    /// The number of code lengths read.
    have: usize,
    lens: [u16; 320],
    work: [u16; 288],
    /// The table of the literal/length code, then that of the distance code
    /// from `dist_start`.
    codes: Vec<Code>,
    lenbits: u32,
    dist_start: usize,
    distbits: u32,
    /// The tables of a block with fixed codes, `inflate_fixed()`.
    fixed: Vec<Code>,
    msg: &'static str,
}

impl Inflate {
    fn new() -> Self {
        // `buildtables()` of inftrees.c.
        let mut fixed = vec![Code::default(); 544];
        let mut work = [0u16; 288];
        let mut lens = [0u16; 288];
        for (sym, len) in lens.iter_mut().enumerate() {
            *len = match sym {
                0..=143 => 8,
                144..=255 => 9,
                256..=279 => 7,
                _ => 8,
            };
        }
        let mut bits = 9;
        let (len_table, dist_table) = fixed.split_at_mut(512);
        inflate_table(CodeType::Lens, &lens, len_table, &mut bits, &mut work);
        bits = 5;
        inflate_table(CodeType::Dists, &[5; 32], dist_table, &mut bits, &mut work);

        Inflate {
            mode: Mode::Head,
            last: false,
            flags: 0,
            check: 0,
            total: 0,
            hold: 0,
            bits: 0,
            length: 0,
            offset: 0,
            extra: 0,
            window: vec![0; WSIZE],
            whave: 0,
            wnext: 0,
            ncode: 0,
            nlen: 0,
            ndist: 0,
            have: 0,
            lens: [0; 320],
            work,
            codes: vec![Code::default(); ENOUGH_LENS + ENOUGH_DISTS],
            lenbits: 0,
            dist_start: 0,
            distbits: 0,
            fixed,
            msg: "",
        }
    }

    /// `inflateReset()`. Makes the state ready for the next member.
    fn reset(&mut self) {
        self.mode = Mode::Head;
        self.last = false;
        self.total = 0;
        self.hold = 0;
        self.bits = 0;
        self.whave = 0;
        self.wnext = 0;
        self.msg = "";
    }

    /// `updatewindow()`. Keeps the end of the output of a call for matches
    /// of later calls.
    fn update_window(&mut self, output: &[u8]) {
        if output.len() >= WSIZE {
            self.window.copy_from_slice(&output[output.len() - WSIZE..]);
            self.wnext = 0;
            self.whave = WSIZE;
            return;
        }
        let first = (WSIZE - self.wnext).min(output.len());
        self.window[self.wnext..self.wnext + first].copy_from_slice(&output[..first]);
        let rest = output.len() - first;
        if rest != 0 {
            self.window[..rest].copy_from_slice(&output[first..]);
            self.wnext = rest;
            self.whave = WSIZE;
        } else {
            self.wnext += first;
            if self.wnext == WSIZE {
                self.wnext = 0;
            }
            if self.whave < WSIZE {
                self.whave += first;
            }
        }
    }

    /// `inflate()` with `Z_NO_FLUSH` for a stream that is a gzip member.
    /// Returns the number of input bytes used, the number of output bytes
    /// written and the status.
    ///
    /// The decoder stops where that of zlib stops. It asks for an input
    /// byte only when the bits at hand do not decide the next step, and it
    /// goes on after the output is full until it has a byte to write, so
    /// that an error or the end of the member after the last byte is seen
    /// in the same call. `inflate_fast()` is left out, it stops at the same
    /// points.
    fn inflate(&mut self, input: &[u8], output: &mut [u8]) -> (usize, usize, Status) {
        // The order of the lengths of the code length code, RFC 1951 3.2.7.
        const ORDER: [usize; 19] = [
            16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
        ];

        let mut next = 0usize; // input used
        let mut put = 0usize; // output written
        let mut checked = 0usize; // output that is in the check already
        let mut hold = self.hold;
        let mut bits = self.bits;
        let mut status = Status::Ok;

        'run: loop {
            // `PULLBYTE()`. Leaves the loop when the input is used up.
            macro_rules! pull_byte {
                () => {
                    if next == input.len() {
                        break 'run;
                    }
                    hold |= u64::from(input[next]) << bits;
                    next += 1;
                    bits += 8;
                };
            }
            // `NEEDBITS(n)`
            macro_rules! need_bits {
                ($n:expr) => {
                    while bits < $n {
                        pull_byte!();
                    }
                };
            }
            // `BITS(n)`
            macro_rules! peek {
                ($n:expr) => {
                    (hold & ((1u64 << $n) - 1)) as usize
                };
            }
            // `DROPBITS(n)`
            macro_rules! drop_bits {
                ($n:expr) => {
                    hold >>= $n;
                    bits -= $n;
                };
            }
            // `INITBITS()`
            macro_rules! init_bits {
                () => {
                    hold = 0;
                    bits = 0;
                };
            }
            macro_rules! bad {
                ($msg:expr) => {
                    self.msg = $msg;
                    self.mode = Mode::Bad;
                };
            }
            // The header CRC covers the header only when the flag asks for it.
            macro_rules! header_crc {
                ($n:expr) => {
                    if self.flags & 0x0200 != 0 {
                        self.check = crc32(self.check, &hold.to_le_bytes()[..$n]);
                    }
                };
            }
            // Finds the entry of a code for the bits at hand. `$start` is the
            // start of the table, `$root` the number of its index bits.
            macro_rules! decode {
                ($start:expr, $root:expr) => {{
                    let mut here;
                    loop {
                        here = self.codes[$start + peek!($root)];
                        if u32::from(here.bits) <= bits {
                            break;
                        }
                        pull_byte!();
                    }
                    here
                }};
            }
            // Follows the link of a root entry into its second table.
            macro_rules! decode_second {
                ($start:expr, $last:expr) => {{
                    let last: Code = $last;
                    let mut here;
                    loop {
                        here = self.codes[$start
                            + usize::from(last.val)
                            + (peek!(u32::from(last.bits) + u32::from(last.op)) >> last.bits)];
                        if u32::from(last.bits) + u32::from(here.bits) <= bits {
                            break;
                        }
                        pull_byte!();
                    }
                    drop_bits!(u32::from(last.bits));
                    here
                }};
            }

            match self.mode {
                Mode::Head => {
                    need_bits!(16);
                    if hold == 0x8b1f {
                        self.check = crc32(0, &[0x1f, 0x8b]);
                        init_bits!();
                        self.mode = Mode::Flags;
                    } else {
                        // Only a gzip header is allowed here.
                        bad!("incorrect header check");
                    }
                }
                Mode::Flags => {
                    need_bits!(16);
                    self.flags = hold as u32;
                    if self.flags & 0xff != 8 {
                        bad!("unknown compression method");
                        continue;
                    }
                    if self.flags & 0xe000 != 0 {
                        bad!("unknown header flags set");
                        continue;
                    }
                    header_crc!(2);
                    init_bits!();
                    self.mode = Mode::Time;
                }
                Mode::Time => {
                    need_bits!(32);
                    header_crc!(4);
                    init_bits!();
                    self.mode = Mode::Os;
                }
                Mode::Os => {
                    need_bits!(16);
                    header_crc!(2);
                    init_bits!();
                    self.mode = Mode::ExLen;
                }
                Mode::ExLen => {
                    if self.flags & 0x0400 != 0 {
                        need_bits!(16);
                        self.length = hold as usize;
                        header_crc!(2);
                        init_bits!();
                    }
                    self.mode = Mode::Extra;
                }
                Mode::Extra => {
                    if self.flags & 0x0400 != 0 {
                        let copy = self.length.min(input.len() - next);
                        if copy != 0 {
                            if self.flags & 0x0200 != 0 {
                                self.check = crc32(self.check, &input[next..next + copy]);
                            }
                            next += copy;
                            self.length -= copy;
                        }
                        if self.length != 0 {
                            break 'run;
                        }
                    }
                    self.length = 0;
                    self.mode = Mode::Name;
                }
                Mode::Name | Mode::Comment => {
                    // A string that ends with a zero byte.
                    let flag = if self.mode == Mode::Name {
                        0x0800
                    } else {
                        0x1000
                    };
                    if self.flags & flag != 0 {
                        if next == input.len() {
                            break 'run;
                        }
                        let rest = &input[next..];
                        let end = rest.iter().position(|&byte| byte == 0);
                        let copy = end.map_or(rest.len(), |at| at + 1);
                        if self.flags & 0x0200 != 0 {
                            self.check = crc32(self.check, &rest[..copy]);
                        }
                        next += copy;
                        if end.is_none() {
                            break 'run;
                        }
                    }
                    self.mode = if self.mode == Mode::Name {
                        Mode::Comment
                    } else {
                        Mode::HCrc
                    };
                }
                Mode::HCrc => {
                    if self.flags & 0x0200 != 0 {
                        need_bits!(16);
                        if hold != u64::from(self.check & 0xffff) {
                            bad!("header crc mismatch");
                            continue;
                        }
                        init_bits!();
                    }
                    self.check = 0;
                    self.mode = Mode::Type;
                }
                Mode::Type => {
                    if self.last {
                        // Go to a byte boundary.
                        drop_bits!(bits & 7);
                        self.mode = Mode::Check;
                        continue;
                    }
                    need_bits!(3);
                    self.last = peek!(1) != 0;
                    drop_bits!(1);
                    match peek!(2) {
                        0 => self.mode = Mode::Stored,
                        1 => {
                            self.codes[..544].copy_from_slice(&self.fixed);
                            self.lenbits = 9;
                            self.dist_start = 512;
                            self.distbits = 5;
                            self.mode = Mode::Len;
                        }
                        2 => self.mode = Mode::Table,
                        _ => {
                            bad!("invalid block type");
                        }
                    }
                    drop_bits!(2);
                }
                Mode::Stored => {
                    drop_bits!(bits & 7);
                    need_bits!(32);
                    if (hold & 0xffff) != ((hold >> 16) ^ 0xffff) {
                        bad!("invalid stored block lengths");
                        continue;
                    }
                    self.length = (hold & 0xffff) as usize;
                    init_bits!();
                    self.mode = Mode::Copy;
                }
                Mode::Copy => {
                    if self.length != 0 {
                        let copy = self.length.min(input.len() - next).min(output.len() - put);
                        if copy == 0 {
                            break 'run;
                        }
                        output[put..put + copy].copy_from_slice(&input[next..next + copy]);
                        next += copy;
                        put += copy;
                        self.length -= copy;
                    } else {
                        self.mode = Mode::Type;
                    }
                }
                Mode::Table => {
                    need_bits!(14);
                    self.nlen = peek!(5) + 257;
                    drop_bits!(5);
                    self.ndist = peek!(5) + 1;
                    drop_bits!(5);
                    self.ncode = peek!(4) + 4;
                    drop_bits!(4);
                    if self.nlen > 286 || self.ndist > 30 {
                        bad!("too many length or distance symbols");
                        continue;
                    }
                    self.have = 0;
                    self.mode = Mode::LenLens;
                }
                Mode::LenLens => {
                    while self.have < self.ncode {
                        need_bits!(3);
                        self.lens[ORDER[self.have]] = peek!(3) as u16;
                        self.have += 1;
                        drop_bits!(3);
                    }
                    while self.have < 19 {
                        self.lens[ORDER[self.have]] = 0;
                        self.have += 1;
                    }
                    self.lenbits = 7;
                    if inflate_table(
                        CodeType::Codes,
                        &self.lens[..19],
                        &mut self.codes[..ENOUGH_LENS],
                        &mut self.lenbits,
                        &mut self.work,
                    )
                    .is_none()
                    {
                        bad!("invalid code lengths set");
                        continue;
                    }
                    self.have = 0;
                    self.mode = Mode::CodeLens;
                }
                Mode::CodeLens => {
                    let total = self.nlen + self.ndist;
                    while self.have < total {
                        let here = decode!(0, self.lenbits);
                        let here_bits = u32::from(here.bits);
                        if here.val < 16 {
                            drop_bits!(here_bits);
                            self.lens[self.have] = here.val;
                            self.have += 1;
                            continue;
                        }
                        let (len, copy);
                        if here.val == 16 {
                            need_bits!(here_bits + 2);
                            drop_bits!(here_bits);
                            if self.have == 0 {
                                bad!("invalid bit length repeat");
                                break;
                            }
                            len = self.lens[self.have - 1];
                            copy = 3 + peek!(2);
                            drop_bits!(2);
                        } else if here.val == 17 {
                            need_bits!(here_bits + 3);
                            drop_bits!(here_bits);
                            len = 0;
                            copy = 3 + peek!(3);
                            drop_bits!(3);
                        } else {
                            need_bits!(here_bits + 7);
                            drop_bits!(here_bits);
                            len = 0;
                            copy = 11 + peek!(7);
                            drop_bits!(7);
                        }
                        if self.have + copy > total {
                            bad!("invalid bit length repeat");
                            break;
                        }
                        self.lens[self.have..self.have + copy].fill(len);
                        self.have += copy;
                    }
                    if self.mode == Mode::Bad {
                        continue;
                    }
                    if self.lens[256] == 0 {
                        bad!("invalid code -- missing end-of-block");
                        continue;
                    }
                    self.lenbits = 9;
                    let Some(used) = inflate_table(
                        CodeType::Lens,
                        &self.lens[..self.nlen],
                        &mut self.codes[..ENOUGH_LENS],
                        &mut self.lenbits,
                        &mut self.work,
                    ) else {
                        bad!("invalid literal/lengths set");
                        continue;
                    };
                    self.dist_start = used;
                    self.distbits = 6;
                    if inflate_table(
                        CodeType::Dists,
                        &self.lens[self.nlen..total],
                        &mut self.codes[used..used + ENOUGH_DISTS],
                        &mut self.distbits,
                        &mut self.work,
                    )
                    .is_none()
                    {
                        bad!("invalid distances set");
                        continue;
                    }
                    self.mode = Mode::Len;
                }
                Mode::Len => {
                    let mut here = decode!(0, self.lenbits);
                    if here.op != 0 && here.op & 0xf0 == 0 {
                        here = decode_second!(0, here);
                    }
                    drop_bits!(u32::from(here.bits));
                    self.length = usize::from(here.val);
                    if here.op == 0 {
                        // A literal. `Mode::Lit` is for the full output only.
                        if put < output.len() {
                            output[put] = here.val as u8;
                            put += 1;
                        } else {
                            self.mode = Mode::Lit;
                        }
                    } else if here.op & 32 != 0 {
                        self.mode = Mode::Type;
                    } else if here.op & 64 != 0 {
                        bad!("invalid literal/length code");
                    } else {
                        self.extra = u32::from(here.op & 15);
                        self.mode = Mode::LenExt;
                    }
                }
                Mode::LenExt => {
                    if self.extra != 0 {
                        need_bits!(self.extra);
                        self.length += peek!(self.extra);
                        drop_bits!(self.extra);
                    }
                    self.mode = Mode::Dist;
                }
                Mode::Dist => {
                    let mut here = decode!(self.dist_start, self.distbits);
                    if here.op & 0xf0 == 0 {
                        here = decode_second!(self.dist_start, here);
                    }
                    drop_bits!(u32::from(here.bits));
                    if here.op & 64 != 0 {
                        bad!("invalid distance code");
                        continue;
                    }
                    self.offset = usize::from(here.val);
                    self.extra = u32::from(here.op & 15);
                    self.mode = Mode::DistExt;
                }
                Mode::DistExt => {
                    if self.extra != 0 {
                        need_bits!(self.extra);
                        self.offset += peek!(self.extra);
                        drop_bits!(self.extra);
                    }
                    self.mode = Mode::Match;
                }
                Mode::Match => {
                    let left = output.len() - put;
                    if left == 0 {
                        break 'run;
                    }
                    let copy;
                    if self.offset > put {
                        // The match starts in the output of an earlier call.
                        let back = self.offset - put;
                        if back > self.whave {
                            bad!("invalid distance too far back");
                            continue;
                        }
                        let (from, room) = if back > self.wnext {
                            (WSIZE - (back - self.wnext), back - self.wnext)
                        } else {
                            (self.wnext - back, back)
                        };
                        copy = room.min(self.length).min(left);
                        output[put..put + copy].copy_from_slice(&self.window[from..from + copy]);
                    } else {
                        copy = self.length.min(left);
                        let from = put - self.offset;
                        if self.offset >= copy {
                            output.copy_within(from..from + copy, put);
                        } else {
                            // The match overlaps itself and repeats.
                            for at in 0..copy {
                                output[put + at] = output[from + at];
                            }
                        }
                    }
                    put += copy;
                    self.length -= copy;
                    if self.length == 0 {
                        self.mode = Mode::Len;
                    }
                }
                Mode::Lit => {
                    if put == output.len() {
                        break 'run;
                    }
                    output[put] = self.length as u8;
                    put += 1;
                    self.mode = Mode::Len;
                }
                Mode::Check => {
                    need_bits!(32);
                    self.total += (put - checked) as u64;
                    self.check = crc32(self.check, &output[checked..put]);
                    checked = put;
                    if hold != u64::from(self.check) {
                        bad!("incorrect data check");
                        continue;
                    }
                    init_bits!();
                    self.mode = Mode::Length;
                }
                Mode::Length => {
                    need_bits!(32);
                    if hold != self.total & 0xffff_ffff {
                        bad!("incorrect length check");
                        continue;
                    }
                    init_bits!();
                    self.mode = Mode::Done;
                }
                Mode::Done => {
                    status = Status::StreamEnd;
                    break 'run;
                }
                Mode::Bad => {
                    status = Status::DataError;
                    break 'run;
                }
            }
        }

        // `inf_leave`
        self.hold = hold;
        self.bits = bits;
        self.update_window(&output[..put]);
        self.total += (put - checked) as u64;
        self.check = crc32(self.check, &output[checked..put]);
        if next == 0 && put == 0 && status == Status::Ok {
            status = Status::BufError;
        }
        (next, put, status)
    }
}

/// What `gzerror()` reports after the name of the file and `": "`.
#[derive(Debug)]
pub enum GzError {
    /// A message of zlib.
    Message(&'static str),
    /// Reading failed. zlib gives the text of `strerror()`.
    Io(std::io::Error),
}

/// `state->how` of gzguts.h.
#[derive(Clone, Copy, PartialEq, Eq)]
enum How {
    /// Look for a gzip header.
    Look,
    /// Copy the input as it is.
    Copy,
    /// Decompress a gzip member.
    Gzip,
}

/// A file opened with `gzopen(path, "rb")`.
pub struct GzReader<R> {
    src: R,
    /// The end of the input was read. There may be input in the buffer.
    eof: bool,
    how: How,
    /// -1 at the start, 1 when a member after the first has given no data
    /// yet and so may be junk, 0 inside a member.
    junk: i8,
    /// `state->in`, with `strm.next_in` and `strm.avail_in`.
    inbuf: Vec<u8>,
    in_next: usize,
    in_avail: usize,
    /// `state->out`, with `state->x.next` and `state->x.have`.
    outbuf: Vec<u8>,
    out_next: usize,
    out_have: usize,
    /// `state->err` with `state->msg`. The flag is false for `Z_BUF_ERROR`,
    /// which does not make a read fail.
    err: Option<(bool, GzError)>,
    strm: Inflate,
}

impl<R: Read> GzReader<R> {
    pub fn new(src: R) -> Self {
        GzReader {
            src,
            eof: false,
            how: How::Look,
            junk: -1,
            inbuf: vec![0; GZBUFSIZE],
            in_next: 0,
            in_avail: 0,
            outbuf: vec![0; GZBUFSIZE << 1],
            out_next: 0,
            out_have: 0,
            err: None,
            strm: Inflate::new(),
        }
    }

    /// `gzerror()`. The error that made a read fail, or the note that the
    /// file ended too early, which does not make a read fail.
    pub fn error(&self) -> Option<&GzError> {
        self.err.as_ref().map(|(_, error)| error)
    }

    /// There is an error that `gzread()` reports.
    fn failed(&self) -> bool {
        matches!(self.err, Some((true, _)))
    }

    /// `gz_error()`
    fn set_error(&mut self, serious: bool, message: &'static str) {
        self.err = Some((serious, GzError::Message(message)));
    }

    /// `gz_load()`. Reads until the buffer is full, the input ends or a
    /// read fails. Returns the number of bytes and the failure.
    fn load(src: &mut R, eof: &mut bool, buf: &mut [u8]) -> (usize, Option<std::io::Error>) {
        let mut have = 0;
        while have < buf.len() {
            match src.read(&mut buf[have..]) {
                Ok(0) => {
                    *eof = true;
                    break;
                }
                Ok(n) => have += n,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return (have, Some(error)),
            }
        }
        (have, None)
    }

    /// Keeps the failure of a `load()`. Returns false when there is one.
    fn loaded(&mut self, failure: Option<std::io::Error>) -> bool {
        if let Some(error) = failure {
            self.err = Some((true, GzError::Io(error)));
            return false;
        }
        true
    }

    /// `gz_avail()`. Moves what is left of the input to the start of the
    /// buffer and fills the rest. Returns false after an error.
    fn avail(&mut self) -> bool {
        if self.failed() {
            return false;
        }
        if !self.eof {
            self.inbuf
                .copy_within(self.in_next..self.in_next + self.in_avail, 0);
            let (got, failure) = Self::load(
                &mut self.src,
                &mut self.eof,
                &mut self.inbuf[self.in_avail..],
            );
            if !self.loaded(failure) {
                return false;
            }
            self.in_avail += got;
            self.in_next = 0;
        }
        true
    }

    /// `gz_look()`. Decides at the start whether the file is gzip or is
    /// copied, and starts each later member. Returns false after an error.
    fn look(&mut self) -> bool {
        // After the first member the next one is taken as gzip. If it is
        // not, it counts as junk as long as it has given no data.
        if self.junk == 0 {
            if self.in_avail == 0 {
                if !self.avail() {
                    return false;
                }
                if self.in_avail == 0 {
                    return true;
                }
            }
            self.strm.reset();
            self.how = How::Gzip;
            self.junk = 1;
            return true;
        }

        // At the start the first four bytes decide. Nothing to read is an
        // empty file that is copied.
        if !self.avail() {
            return false;
        }
        if self.in_avail == 0 {
            return true;
        }
        let head = &self.inbuf[self.in_next..self.in_next + self.in_avail];
        if head.len() > 3 && head[0] == 31 && head[1] == 139 && head[2] == 8 && head[3] < 32 {
            self.strm.reset();
            self.how = How::Gzip;
            self.junk = 0;
            return true;
        }

        // No gzip header. What was read goes to the output buffer.
        self.outbuf[..self.in_avail]
            .copy_from_slice(&self.inbuf[self.in_next..self.in_next + self.in_avail]);
        self.out_next = 0;
        self.out_have = self.in_avail;
        self.in_avail = 0;
        self.how = How::Copy;
        true
    }

    /// `gz_decomp()`. Decompresses into `out` up to the end of the member
    /// and returns the number of bytes written and whether all went well.
    /// With an error the bytes before it are still there.
    fn decomp(&mut self, out: &mut [u8]) -> (usize, bool) {
        let mut put = 0;
        let mut status = Status::Ok;
        loop {
            if self.in_avail == 0 && !self.avail() {
                status = Status::DataError;
                break;
            }
            if self.in_avail == 0 {
                self.set_error(false, "unexpected end of file");
                break;
            }
            let input = &self.inbuf[self.in_next..self.in_next + self.in_avail];
            let (used, made, result) = self.strm.inflate(input, &mut out[put..]);
            self.in_next += used;
            self.in_avail -= used;
            put += made;
            status = result;
            if put != 0 {
                // Any data marks the member as a real one.
                self.junk = 0;
            }
            if status == Status::DataError {
                if self.junk == 1 {
                    // Junk after the last member is ignored.
                    self.in_avail = 0;
                    self.eof = true;
                    self.how = How::Look;
                    status = Status::Ok;
                    break;
                }
                let message = if self.strm.msg.is_empty() {
                    "compressed data error"
                } else {
                    self.strm.msg
                };
                self.set_error(true, message);
                break;
            }
            if put == out.len() || status == Status::StreamEnd {
                break;
            }
        }
        if status == Status::StreamEnd {
            // Look for another member.
            self.junk = 0;
            self.how = How::Look;
            return (put, true);
        }
        (put, status == Status::Ok)
    }

    /// `gz_fetch()`. Puts data into the output buffer, which is empty.
    /// Returns false after an error, which may leave data in the buffer.
    fn fetch(&mut self) -> bool {
        if self.failed() {
            return false;
        }
        loop {
            match self.how {
                How::Look => {
                    if !self.look() {
                        return false;
                    }
                    if self.how == How::Look {
                        return true;
                    }
                }
                How::Copy => {
                    let (got, failure) = Self::load(&mut self.src, &mut self.eof, &mut self.outbuf);
                    self.out_next = 0;
                    self.out_have = got;
                    return self.loaded(failure);
                }
                How::Gzip => {
                    let mut out = std::mem::take(&mut self.outbuf);
                    let (made, ok) = self.decomp(&mut out);
                    self.outbuf = out;
                    self.out_next = 0;
                    self.out_have = made;
                    if !ok {
                        return false;
                    }
                }
            }
            if self.out_have != 0 || (self.eof && self.in_avail == 0) {
                return true;
            }
        }
    }

    /// `gz_read()`. Reads until `buf` is full, the file ends or an error
    /// shows, and returns the number of bytes read.
    fn read_some(&mut self, buf: &mut [u8]) -> usize {
        let mut got = 0;
        let mut failed = false;
        while got < buf.len() && !failed {
            let room = buf.len() - got;
            let n;
            if self.out_have != 0 {
                // First what the output buffer has.
                n = self.out_have.min(room);
                buf[got..got + n].copy_from_slice(&self.outbuf[self.out_next..self.out_next + n]);
                self.out_next += n;
                self.out_have -= n;
                if self.err.is_some() {
                    // The error that `fetch()` left for later.
                    failed = true;
                }
            } else if self.eof && self.in_avail == 0 {
                if self.how == How::Gzip && self.err.is_none() {
                    self.set_error(false, "unexpected end of file");
                }
                break;
            } else if self.how == How::Look || room < GZBUFSIZE << 1 {
                // A small request or a new member goes through the output
                // buffer. An error with data in the buffer shows after the
                // data is copied.
                if !self.fetch() && self.out_have == 0 {
                    failed = true;
                }
                continue;
            } else if self.how == How::Copy {
                let (count, failure) = Self::load(&mut self.src, &mut self.eof, &mut buf[got..]);
                n = count;
                failed = !self.loaded(failure);
            } else {
                // A large request is decompressed into the buffer of the
                // caller.
                let (made, ok) = self.decomp(&mut buf[got..]);
                n = made;
                failed = !ok;
            }
            got += n;
        }
        got
    }

    /// `gzread()`. Fills `buf` and returns the number of bytes, which is
    /// less than the length of `buf` only at the end of the file or before
    /// an error. `Err` stands for the return value -1.
    pub fn read(&mut self, buf: &mut [u8]) -> Result<usize, &GzError> {
        // After an error the data before it is given first.
        if !(self.failed() && self.out_have == 0) {
            if i32::try_from(buf.len()).is_err() {
                if !self.failed() {
                    self.set_error(true, "request does not fit in an int");
                }
            } else {
                let got = self.read_some(buf);
                if got != 0 || !self.failed() {
                    return Ok(got);
                }
            }
        }
        match &self.err {
            Some((_, error)) => Err(error),
            // Not reached, a failed read has its error.
            None => Ok(0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORDS: [&str; 16] = [
        "alpha", "beta", "gamma", "delta", "pcre", "grep", "zlib", "bzip", "x", "yy", "zzz",
        "line", "The", "quick", "brown", "fox",
    ];

    /// The text of the files in `tests/data`. They are made with the zlib
    /// module of Python from lines of these words: `text0.gz`, `text1.gz`
    /// and `text9.gz` at the levels 0, 1 and 9, `long9.gz` with a text
    /// longer than the window, `members.gz` with two members, of which the
    /// first has every optional header field and the second has fixed codes.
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
    /// Returns the data and the message of the failure.
    fn read_all<R: Read>(src: R, size: usize) -> (Vec<u8>, Option<&'static str>) {
        let mut reader = GzReader::new(src);
        let mut data = Vec::new();
        let mut buf = vec![0; size];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => return (data, None),
                Ok(n) => data.extend_from_slice(&buf[..n]),
                Err(GzError::Message(text)) => return (data, Some(*text)),
                Err(GzError::Io(_)) => return (data, Some("io")),
            }
        }
    }

    /// A member with the deflate data `body` for the text `data`.
    fn member(body: &[u8], data: &[u8]) -> Vec<u8> {
        let mut file = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 2, 3];
        file.extend_from_slice(body);
        file.extend_from_slice(&crc32(0, data).to_le_bytes());
        file.extend_from_slice(&(data.len() as u32).to_le_bytes());
        file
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

    const SIZES: [usize; 7] = [1, 7, 100, 16383, 16384, 61440, 100_000];

    #[test]
    fn crc_of_the_check_string() {
        assert_eq!(crc32(0, b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xcbf4_3926);
    }

    #[test]
    fn files_of_every_level() {
        let cases = [
            ("text0.gz", sample_text(100, 2)),
            ("text1.gz", sample_text(400, 1)),
            ("text9.gz", sample_text(400, 1)),
            ("long9.gz", sample_text(2000, 5)),
        ];
        for (name, text) in cases {
            let file = file(name);
            for size in SIZES {
                let (data, error) = read_all(&file[..], size);
                assert_eq!(error, None, "{name} by {size}");
                assert!(data == text, "{name} by {size}");
            }
        }
    }

    #[test]
    fn file_of_the_original() {
        let (text, error) = read_all(&upstream("grepinputC.gz")[..], 61440);
        assert_eq!(error, None);
        // RunGrepTest searches the file for 'one|two'.
        let mut output: Vec<u8> = text
            .split_inclusive(|&byte| byte == b'\n')
            .filter(|line| line.windows(3).any(|word| word == b"one" || word == b"two"))
            .flatten()
            .copied()
            .collect();
        output.extend_from_slice(b"RC=0\n");
        assert_eq!(output, upstream("grepoutputCgz"));
    }

    #[test]
    fn members_are_read_as_one_file() {
        let file = file("members.gz");
        let text = [sample_text(50, 3), sample_text(50, 4)].concat();
        for size in SIZES {
            assert!(
                read_all(&file[..], size) == (text.clone(), None),
                "by {size}"
            );
        }
        // Members without data between two others.
        let empty = member(&[3, 0], b"");
        let joined = [&file[..], &empty, &empty, &file].concat();
        assert!(read_all(&joined[..], 100) == ([&text[..], &text].concat(), None));
        assert!(read_all(&empty[..], 100) == (Vec::new(), None));
    }

    #[test]
    fn slow_input_gives_the_same() {
        let file = file("long9.gz");
        let text = sample_text(2000, 5);
        for step in [1, 3, 5000] {
            let src = Slow {
                data: &file,
                step,
                fail: false,
            };
            assert!(read_all(src, 20480) == (text.clone(), None), "step {step}");
        }
    }

    #[test]
    fn file_without_gzip_header_is_copied() {
        let text = sample_text(4000, 9);
        let cases: [&[u8]; 9] = [
            b"",
            b"\x1f",
            b"\x1f\x8b",
            b"\x1f\x8b\x08",
            b"\x1f\x8b\x08\x20 flags that gzip does not have\n",
            b"\x1f\x8b\x07\x00 another method\n",
            b"plain\ntext\n",
            &text,
            &text[..GZBUFSIZE],
        ];
        for plain in cases {
            for size in SIZES {
                let (data, error) = read_all(plain, size);
                assert_eq!(error, None);
                assert!(data == plain, "{} bytes by {size}", plain.len());
            }
        }
    }

    #[test]
    fn junk_after_a_member_is_ignored() {
        let file = file("text9.gz");
        let text = sample_text(400, 1);
        let tails: [&[u8]; 7] = [
            b"x",
            b"junk\n",
            b"\x1f",
            b"\x1f\x8b\x08",
            // A header of another method, a header with unknown flags.
            b"\x1f\x8b\x07\x00\0\0\0\0\x02\x03\x03\x00\0\0\0\0\0\0\0\0",
            b"\x1f\x8b\x08\xe0\0\0\0\0\x02\x03\x03\x00\0\0\0\0\0\0\0\0",
            // A member that goes wrong before it gives data.
            b"\x1f\x8b\x08\x00\0\0\0\0\x02\x03\x07\0\0\0\0\0\0\0\0\0\0",
        ];
        for tail in tails {
            let joined = [&file[..], tail].concat();
            for size in [10, 100_000] {
                let (data, error) = read_all(&joined[..], size);
                assert_eq!(error, None, "{tail:?} by {size}");
                assert!(data == text, "{tail:?} by {size}");
            }
        }
    }

    #[test]
    fn later_member_fails_after_it_gave_data() {
        let file = file("text9.gz");
        let text = sample_text(400, 1);
        let mut second = file.clone();
        let at = second.len() - 8;
        second[at] ^= 1;
        let joined = [&file[..], &second].concat();
        for size in [10, 100_000] {
            let (data, error) = read_all(&joined[..], size);
            assert_eq!(error, Some("incorrect data check"), "by {size}");
            assert!(data == [&text[..], &text].concat(), "by {size}");
        }
    }

    #[test]
    fn early_end_gives_the_data_and_no_failure() {
        let file = file("long9.gz");
        let text = sample_text(2000, 5);
        let mut last = 0;
        let end = file.len();
        for cut in [4, 9, 10, 11, 100, 4000, 8192, 8193, end - 9, end - 1] {
            let mut reader = GzReader::new(&file[..cut]);
            let mut data = vec![0; text.len() + 1];
            let got = reader.read(&mut data).expect("no failure");
            assert!(data[..got] == text[..got], "cut {cut}");
            assert!(got >= last && (got < text.len() || cut >= end - 9));
            last = got;
            assert_eq!(reader.read(&mut data).ok(), Some(0));
            assert!(matches!(
                reader.error(),
                Some(GzError::Message("unexpected end of file"))
            ));
            // The same with small requests.
            assert!(read_all(&file[..cut], 100) == (text[..got].to_vec(), None));
        }
    }

    #[test]
    fn damage_fails_after_the_data_before_it() {
        let file = file("text9.gz");
        let text = sample_text(400, 1);
        let end = file.len();
        for (at, message) in [
            (end - 8, "incorrect data check"),
            (end - 1, "incorrect length check"),
        ] {
            let mut damaged = file.clone();
            damaged[at] ^= 0x40;
            // A request with room to spare, one that the text fills, and
            // small ones: the data comes first, then the failure, which
            // stays.
            for size in [text.len() + 1, text.len(), 100, 1] {
                let mut reader = GzReader::new(&damaged[..]);
                let mut data = Vec::new();
                let mut buf = vec![0; size];
                let failure = loop {
                    match reader.read(&mut buf) {
                        Ok(n) => {
                            assert_ne!(n, 0);
                            data.extend_from_slice(&buf[..n]);
                        }
                        Err(GzError::Message(text)) => break *text,
                        Err(GzError::Io(error)) => panic!("{error}"),
                    }
                };
                assert_eq!(failure, message);
                assert!(data == text, "by {size}");
                assert!(reader.read(&mut buf).is_err());
            }
        }
    }

    #[test]
    fn damage_gives_the_same_with_every_request_size() {
        let file = file("long9.gz");
        let mut failures = 0;
        for at in (10..file.len()).step_by(97) {
            let mut damaged = file.clone();
            damaged[at] ^= 0x21;
            let first = read_all(&damaged[..], 1);
            failures += usize::from(first.1.is_some());
            for size in [100, 16384, 20480, 61440, 1_000_000] {
                assert!(read_all(&damaged[..], size) == first, "at {at} by {size}");
            }
        }
        assert!(failures > 50);
    }

    #[test]
    fn random_damage_ends_in_data_or_a_failure() {
        let mut state = 7u32;
        let mut next = |below: usize| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 8) as usize % below
        };
        for name in ["text0.gz", "text1.gz", "text9.gz", "members.gz", "long9.gz"] {
            let file = file(name);
            for _ in 0..400 {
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
    fn messages_of_damaged_deflate_data() {
        // Each is the start of the deflate data of a member. The original
        // pcre2grep prints these messages for them.
        let cases: [(&str, &[u8]); 11] = [
            ("invalid block type", &[0x07]),
            (
                "invalid stored block lengths",
                &[0x01, 0x05, 0x00, 0x05, 0x00],
            ),
            (
                "too many length or distance symbols",
                &[0xf5, 0x00, 0x00, 0x00, 0x00],
            ),
            ("invalid code lengths set", &[0x05, 0x00, 0x92, 0x04, 0x00]),
            ("invalid bit length repeat", &[0x05, 0x00, 0x12, 0x00, 0x00]),
            (
                "invalid code -- missing end-of-block",
                &[0x05, 0x00, 0x80, 0xe4, 0x7f, 0x1b, 0x00],
            ),
            (
                "invalid literal/lengths set",
                &[
                    0x05, 0x80, 0x01, 0x05, 0x00, 0x00, 0x00, 0x80, 0xfe, 0xbf, 0x0e, 0x00,
                ],
            ),
            (
                "invalid distances set",
                &[
                    0x05, 0xc0, 0x01, 0x09, 0x00, 0x00, 0x00, 0x80, 0xa0, 0xff, 0xaf, 0x0d, 0x00,
                ],
            ),
            // Fixed codes: the symbol 286, a length with the distance code
            // 30, a match at the start of the data.
            ("invalid literal/length code", &[0x1b, 0x03, 0x00]),
            ("invalid distance code", &[0x03, 0x3e, 0x00]),
            ("invalid distance too far back", &[0x03, 0x02, 0x00]),
        ];
        for (message, body) in cases {
            let file = member(&[body, &[0; 8]].concat(), b"");
            for size in [1, 100_000] {
                assert!(read_all(&file[..], size) == (Vec::new(), Some(message)));
            }
        }
    }

    #[test]
    fn header_check_of_the_first_member() {
        let mut file = file("members.gz");
        // The comment is covered by the header check.
        let at = file
            .windows(9)
            .position(|part| part == b"a comment")
            .expect("comment");
        file[at] ^= 1;
        assert!(read_all(&file[..], 100) == (Vec::new(), Some("header crc mismatch")));
    }

    #[test]
    fn failure_of_the_input() {
        let file = file("long9.gz");
        let text = sample_text(2000, 5);
        let src = Slow {
            data: &file[..5000],
            step: 4096,
            fail: true,
        };
        let (data, error) = read_all(src, 100);
        assert_eq!(error, Some("io"));
        assert!(data[..] == text[..data.len()]);
        // A plain file.
        let src = Slow {
            data: &text[..20000],
            step: 4096,
            fail: true,
        };
        let (data, error) = read_all(src, 61440);
        assert_eq!(error, Some("io"));
        assert!(data[..] == text[..data.len()]);
    }
}
