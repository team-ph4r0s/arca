//! ITU-T T.4 / T.6 (`CCITTFaxDecode`) 1-bit bi-level image decoder (ISO 32000-1 §7.4.6).
//!
//! Supports Group 4 (`K < 0`), Group 3 1D (`K == 0`), and Group 3 2D (`K > 0`).
//! Pure safe Rust with strict row, column, and output-byte bounds.

#![allow(
    clippy::unusual_byte_groupings,
    reason = "ITU-T T.4/T.6 codes written MSB-first in 4-bit groups matching the spec tables"
)]

/// Maximum image width in pixels accepted by the decoder.
const MAX_COLUMNS: usize = 32_768;

/// Maximum number of decoded rows accepted by the decoder (in addition to `max_out`).
const MAX_ROWS: usize = 1_000_000;

/// Maximum code length across all T.4 / T.6 Huffman tables.
const MAX_CODE_LEN: u8 = 13;

/// Maximum code length in the 2D mode table.
const MAX_2D_LEN: u8 = 7;

/// Decoded parameters from a PDF `/CCITTFaxDecode` `/DecodeParms` dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CcittParams {
    /// Encoding scheme: `< 0` Group 4, `== 0` Group 3 1D, `> 0` Group 3 2D.
    pub(super) k: i64,
    /// If true, end-of-line bit patterns (`000000000001`) are required/expected.
    pub(super) end_of_line: bool,
    /// If true, skip bits to start each encoded line on a byte boundary.
    pub(super) encoded_byte_align: bool,
    /// Width of the image in pixels (default `1728`).
    pub(super) columns: usize,
    /// Height of the image in pixels (`0` means decode until EOF/EOFB).
    pub(super) rows: usize,
    /// If true, expect an end-of-block pattern (EOFB for G4, RTC for G3).
    pub(super) end_of_block: bool,
    /// If false (PDF default), output bit `1` = white and `0` = black.
    /// If true, output bit `1` = black and `0` = white.
    pub(super) black_is_1: bool,
    /// Consecutive damaged rows tolerated when EOL resynchronisation is possible.
    pub(super) damaged_rows_before_error: usize,
}

impl Default for CcittParams {
    fn default() -> Self {
        Self {
            k: 0,
            end_of_line: false,
            encoded_byte_align: false,
            columns: 1728,
            rows: 0,
            end_of_block: true,
            black_is_1: false,
            damaged_rows_before_error: 0,
        }
    }
}

/// One Huffman table entry stored MSB-first in the low `len` bits of `bits`.
#[derive(Debug, Clone, Copy)]
struct Code {
    bits: u16,
    len: u8,
    val: u16,
}

const fn c(bits: u16, len: u8, val: u16) -> Code {
    Code { bits, len, val }
}

/// 2D coding modes (ITU-T T.4 §4.2.1.3 / T.6 §2.2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode2D {
    Pass,
    Horizontal,
    Vertical(i8),
}

// White terminating codes (run lengths 0..=63).
const WHITE_TERM: &[Code] = &[
    c(0b0011_0101, 8, 0),
    c(0b0001_11, 6, 1),
    c(0b0111, 4, 2),
    c(0b1000, 4, 3),
    c(0b1011, 4, 4),
    c(0b1100, 4, 5),
    c(0b1110, 4, 6),
    c(0b1111, 4, 7),
    c(0b1001_1, 5, 8),
    c(0b1010_0, 5, 9),
    c(0b0011_1, 5, 10),
    c(0b0100_0, 5, 11),
    c(0b0010_00, 6, 12),
    c(0b0000_11, 6, 13),
    c(0b1101_00, 6, 14),
    c(0b1101_01, 6, 15),
    c(0b1010_10, 6, 16),
    c(0b1010_11, 6, 17),
    c(0b0100_111, 7, 18),
    c(0b0001_100, 7, 19),
    c(0b0001_000, 7, 20),
    c(0b0010_111, 7, 21),
    c(0b0000_011, 7, 22),
    c(0b0000_100, 7, 23),
    c(0b0101_000, 7, 24),
    c(0b0101_011, 7, 25),
    c(0b0010_011, 7, 26),
    c(0b0100_100, 7, 27),
    c(0b0011_000, 7, 28),
    c(0b0000_0010, 8, 29),
    c(0b0000_0011, 8, 30),
    c(0b0001_1010, 8, 31),
    c(0b0001_1011, 8, 32),
    c(0b0001_0010, 8, 33),
    c(0b0001_0011, 8, 34),
    c(0b0001_0100, 8, 35),
    c(0b0001_0101, 8, 36),
    c(0b0001_0110, 8, 37),
    c(0b0001_0111, 8, 38),
    c(0b0010_1000, 8, 39),
    c(0b0010_1001, 8, 40),
    c(0b0010_1010, 8, 41),
    c(0b0010_1011, 8, 42),
    c(0b0010_1100, 8, 43),
    c(0b0010_1101, 8, 44),
    c(0b0000_0100, 8, 45),
    c(0b0000_0101, 8, 46),
    c(0b0000_1010, 8, 47),
    c(0b0000_1011, 8, 48),
    c(0b0101_0010, 8, 49),
    c(0b0101_0011, 8, 50),
    c(0b0101_0100, 8, 51),
    c(0b0101_0101, 8, 52),
    c(0b0010_0100, 8, 53),
    c(0b0010_0101, 8, 54),
    c(0b0101_1000, 8, 55),
    c(0b0101_1001, 8, 56),
    c(0b0101_1010, 8, 57),
    c(0b0101_1011, 8, 58),
    c(0b0100_1010, 8, 59),
    c(0b0100_1011, 8, 60),
    c(0b0011_0010, 8, 61),
    c(0b0011_0011, 8, 62),
    c(0b0011_0100, 8, 63),
];

// White make-up codes (64..=1728).
const WHITE_MAKEUP: &[Code] = &[
    c(0b1101_1, 5, 64),
    c(0b1001_0, 5, 128),
    c(0b0101_11, 6, 192),
    c(0b0110_111, 7, 256),
    c(0b0011_0110, 8, 320),
    c(0b0011_0111, 8, 384),
    c(0b0110_0100, 8, 448),
    c(0b0110_0101, 8, 512),
    c(0b0110_1000, 8, 576),
    c(0b0110_0111, 8, 640),
    c(0b0110_0110_0, 9, 704),
    c(0b0110_0110_1, 9, 768),
    c(0b0110_1001_0, 9, 832),
    c(0b0110_1001_1, 9, 896),
    c(0b0110_1010_0, 9, 960),
    c(0b0110_1010_1, 9, 1024),
    c(0b0110_1011_0, 9, 1088),
    c(0b0110_1011_1, 9, 1152),
    c(0b0110_1100_0, 9, 1216),
    c(0b0110_1100_1, 9, 1280),
    c(0b0110_1101_0, 9, 1344),
    c(0b0110_1101_1, 9, 1408),
    c(0b0100_1100_0, 9, 1472),
    c(0b0100_1100_1, 9, 1536),
    c(0b0100_1101_0, 9, 1600),
    c(0b0110_00, 6, 1664),
    c(0b0100_1101_1, 9, 1728),
];

// Black terminating codes (run lengths 0..=63).
const BLACK_TERM: &[Code] = &[
    c(0b0000_1101_11, 10, 0),
    c(0b010, 3, 1),
    c(0b11, 2, 2),
    c(0b10, 2, 3),
    c(0b011, 3, 4),
    c(0b0011, 4, 5),
    c(0b0010, 4, 6),
    c(0b0001_1, 5, 7),
    c(0b0001_01, 6, 8),
    c(0b0001_00, 6, 9),
    c(0b0000_100, 7, 10),
    c(0b0000_101, 7, 11),
    c(0b0000_111, 7, 12),
    c(0b0000_0100, 8, 13),
    c(0b0000_0111, 8, 14),
    c(0b0000_1100_0, 9, 15),
    c(0b0000_0101_11, 10, 16),
    c(0b0000_0110_00, 10, 17),
    c(0b0000_0010_00, 10, 18),
    c(0b0000_1100_111, 11, 19),
    c(0b0000_1101_000, 11, 20),
    c(0b0000_1101_100, 11, 21),
    c(0b0000_0110_111, 11, 22),
    c(0b0000_0101_000, 11, 23),
    c(0b0000_0010_111, 11, 24),
    c(0b0000_0011_000, 11, 25),
    c(0b0000_1100_1010, 12, 26),
    c(0b0000_1100_1011, 12, 27),
    c(0b0000_1100_1100, 12, 28),
    c(0b0000_1100_1101, 12, 29),
    c(0b0000_0110_1000, 12, 30),
    c(0b0000_0110_1001, 12, 31),
    c(0b0000_0110_1010, 12, 32),
    c(0b0000_0110_1011, 12, 33),
    c(0b0000_1101_0010, 12, 34),
    c(0b0000_1101_0011, 12, 35),
    c(0b0000_1101_0100, 12, 36),
    c(0b0000_1101_0101, 12, 37),
    c(0b0000_1101_0110, 12, 38),
    c(0b0000_1101_0111, 12, 39),
    c(0b0000_0110_1100, 12, 40),
    c(0b0000_0110_1101, 12, 41),
    c(0b0000_1101_1010, 12, 42),
    c(0b0000_1101_1011, 12, 43),
    c(0b0000_0101_0100, 12, 44),
    c(0b0000_0101_0101, 12, 45),
    c(0b0000_0101_0110, 12, 46),
    c(0b0000_0101_0111, 12, 47),
    c(0b0000_0110_0100, 12, 48),
    c(0b0000_0110_0101, 12, 49),
    c(0b0000_0101_0010, 12, 50),
    c(0b0000_0101_0011, 12, 51),
    c(0b0000_0010_0100, 12, 52),
    c(0b0000_0011_0111, 12, 53),
    c(0b0000_0011_1000, 12, 54),
    c(0b0000_0010_0111, 12, 55),
    c(0b0000_0010_1000, 12, 56),
    c(0b0000_0101_1000, 12, 57),
    c(0b0000_0101_1001, 12, 58),
    c(0b0000_0010_1011, 12, 59),
    c(0b0000_0010_1100, 12, 60),
    c(0b0000_0101_1010, 12, 61),
    c(0b0000_0110_0110, 12, 62),
    c(0b0000_0110_0111, 12, 63),
];

// Black make-up codes (64..=1728).
const BLACK_MAKEUP: &[Code] = &[
    c(0b0000_0011_11, 10, 64),
    c(0b0000_1100_1000, 12, 128),
    c(0b0000_1100_1001, 12, 192),
    c(0b0000_0101_1011, 12, 256),
    c(0b0000_0011_0011, 12, 320),
    c(0b0000_0011_0100, 12, 384),
    c(0b0000_0011_0101, 12, 448),
    c(0b0000_0011_0110_0, 13, 512),
    c(0b0000_0011_0110_1, 13, 576),
    c(0b0000_0010_0101_0, 13, 640),
    c(0b0000_0010_0101_1, 13, 704),
    c(0b0000_0010_0110_0, 13, 768),
    c(0b0000_0010_0110_1, 13, 832),
    c(0b0000_0011_1001_0, 13, 896),
    c(0b0000_0011_1001_1, 13, 960),
    c(0b0000_0011_1010_0, 13, 1024),
    c(0b0000_0011_1010_1, 13, 1088),
    c(0b0000_0011_1011_0, 13, 1152),
    c(0b0000_0011_1011_1, 13, 1216),
    c(0b0000_0010_1001_0, 13, 1280),
    c(0b0000_0010_1001_1, 13, 1344),
    c(0b0000_0010_1010_0, 13, 1408),
    c(0b0000_0010_1010_1, 13, 1472),
    c(0b0000_0010_1101_0, 13, 1536),
    c(0b0000_0010_1101_1, 13, 1600),
    c(0b0000_0011_0010_0, 13, 1664),
    c(0b0000_0011_0010_1, 13, 1728),
];

// Extended make-up codes shared by white and black (1792..=2560).
const COMMON_MAKEUP: &[Code] = &[
    c(0b0000_0001_000, 11, 1792),
    c(0b0000_0001_100, 11, 1856),
    c(0b0000_0001_101, 11, 1920),
    c(0b0000_0001_0010, 12, 1984),
    c(0b0000_0001_0011, 12, 2048),
    c(0b0000_0001_0100, 12, 2112),
    c(0b0000_0001_0101, 12, 2176),
    c(0b0000_0001_0110, 12, 2240),
    c(0b0000_0001_0111, 12, 2304),
    c(0b0000_0001_1100, 12, 2368),
    c(0b0000_0001_1101, 12, 2432),
    c(0b0000_0001_1110, 12, 2496),
    c(0b0000_0001_1111, 12, 2560),
];

// 2D mode table (encoded as `val`: 0 = P, 1 = H, 2 = V(0), 3 = VR(1), 4 = VL(1),
// 5 = VR(2), 6 = VL(2), 7 = VR(3), 8 = VL(3)).
const MODE_2D: &[Code] = &[
    c(0b1, 1, 2),
    c(0b011, 3, 3),
    c(0b010, 3, 4),
    c(0b001, 3, 1),
    c(0b0001, 4, 0),
    c(0b0000_11, 6, 5),
    c(0b0000_10, 6, 6),
    c(0b0000_011, 7, 7),
    c(0b0000_010, 7, 8),
];

/// MSB-first bit reader with bounded buffer refill.
struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    buf: u64,
    bits: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, byte_pos: 0, buf: 0, bits: 0 }
    }

    fn fill(&mut self) {
        while self.bits <= 56 {
            let Some(&b) = self.data.get(self.byte_pos) else {
                break;
            };
            self.byte_pos += 1;
            self.buf = (self.buf << 8) | u64::from(b);
            self.bits += 8;
        }
    }

    /// Peeks up to `n` (1..=24) bits MSB-first, returning `(right_aligned_bits, count)`.
    fn peek_up_to(&mut self, n: u8) -> (u32, u8) {
        self.fill();
        let avail = self.bits.min(n).min(24);
        if avail == 0 {
            return (0, 0);
        }
        let shift = self.bits - avail;
        let mask = (1u64 << avail) - 1;
        let val = u32::try_from((self.buf >> shift) & mask).unwrap_or(0);
        (val, avail)
    }

    fn consume(&mut self, n: u8) {
        self.bits = self.bits.saturating_sub(n);
    }

    fn read_bit(&mut self) -> Option<u8> {
        let (b, avail) = self.peek_up_to(1);
        if avail == 0 {
            return None;
        }
        self.consume(1);
        u8::try_from(b).ok()
    }

    fn align_byte(&mut self) {
        let rem = self.bits % 8;
        self.bits = self.bits.saturating_sub(rem);
    }

    fn bit_pos(&self) -> usize {
        self.byte_pos.saturating_mul(8).saturating_sub(usize::from(self.bits))
    }

    fn is_eof(&mut self) -> bool {
        self.fill();
        self.bits == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EolStatus {
    Found,
    None,
    Eof,
}

fn mask_u32(len: u8) -> u32 {
    if len >= 32 { u32::MAX } else { (1u32 << len).wrapping_sub(1) }
}

fn match_table(reader: &mut BitReader<'_>, table: &[Code], max_len: u8) -> Option<u16> {
    let (window, avail) = reader.peek_up_to(max_len);
    if avail == 0 {
        return None;
    }
    for entry in table {
        if entry.len <= avail {
            let shift = avail - entry.len;
            if (window >> shift) & mask_u32(entry.len) == u32::from(entry.bits) {
                reader.consume(entry.len);
                return Some(entry.val);
            }
        }
    }
    None
}

fn match_run_code(reader: &mut BitReader<'_>, color: u8) -> Option<u16> {
    let (term, makeup) =
        if color == 0 { (WHITE_TERM, WHITE_MAKEUP) } else { (BLACK_TERM, BLACK_MAKEUP) };
    let (window, avail) = reader.peek_up_to(MAX_CODE_LEN);
    if avail == 0 {
        return None;
    }
    for table in [term, makeup, COMMON_MAKEUP] {
        for entry in table {
            if entry.len <= avail {
                let shift = avail - entry.len;
                if (window >> shift) & mask_u32(entry.len) == u32::from(entry.bits) {
                    reader.consume(entry.len);
                    return Some(entry.val);
                }
            }
        }
    }
    None
}

fn read_mode_2d(reader: &mut BitReader<'_>) -> Option<Mode2D> {
    match match_table(reader, MODE_2D, MAX_2D_LEN)? {
        0 => Some(Mode2D::Pass),
        1 => Some(Mode2D::Horizontal),
        2 => Some(Mode2D::Vertical(0)),
        3 => Some(Mode2D::Vertical(1)),
        4 => Some(Mode2D::Vertical(-1)),
        5 => Some(Mode2D::Vertical(2)),
        6 => Some(Mode2D::Vertical(-2)),
        7 => Some(Mode2D::Vertical(3)),
        8 => Some(Mode2D::Vertical(-3)),
        _ => None,
    }
}

/// Checks for optional zero fill bits followed by EOL (`000000000001`).
///
/// Consumes the fill bits and EOL if found; leaves the reader unchanged on `None`.
fn try_consume_eol(reader: &mut BitReader<'_>) -> EolStatus {
    // Save state so we never lose bits when the prefix is a normal Huffman code.
    let saved_byte_pos = reader.byte_pos;
    let saved_buf = reader.buf;
    let saved_bits = reader.bits;

    let mut zeros = 0usize;
    loop {
        reader.fill();
        if reader.bits == 0 {
            return EolStatus::Eof;
        }
        // Fast-skip aligned all-zero bytes when already past the initial buffer.
        if reader.bits >= 8 {
            let top_byte = u8::try_from((reader.buf >> (reader.bits - 8)) & 0xff).unwrap_or(0xff);
            if top_byte == 0 {
                reader.consume(8);
                zeros = zeros.saturating_add(8);
                continue;
            }
        }
        match reader.read_bit() {
            Some(0) => zeros = zeros.saturating_add(1),
            Some(1) => {
                if zeros >= 11 {
                    return EolStatus::Found;
                }
                break;
            }
            _ => return EolStatus::Eof,
        }
    }

    reader.byte_pos = saved_byte_pos;
    reader.buf = saved_buf;
    reader.bits = saved_bits;
    EolStatus::None
}

/// Checks whether the next bits contain another EOL immediately (EOFB / RTC).
fn consume_trailing_eols(reader: &mut BitReader<'_>) -> usize {
    let mut count = 0usize;
    while matches!(try_consume_eol(reader), EolStatus::Found) {
        count = count.saturating_add(1);
        if count >= 16 {
            break;
        }
    }
    count
}

/// Skips forward to the next EOL marker for damaged-row resynchronisation.
fn resync_to_eol(reader: &mut BitReader<'_>) -> bool {
    let mut zeros = 0usize;
    while let Some(bit) = reader.read_bit() {
        if bit == 0 {
            zeros = zeros.saturating_add(1);
        } else {
            if zeros >= 11 {
                return true;
            }
            zeros = 0;
        }
    }
    false
}

/// Decodes one complete run length (zero or more make-up codes plus one terminating code).
fn read_run_length(reader: &mut BitReader<'_>, color: u8, max_len: usize) -> Option<usize> {
    let mut total = 0usize;
    let mut codes = 0usize;
    loop {
        let val = match_run_code(reader, color)?;
        let len = usize::from(val);
        total = total.saturating_add(len);
        codes += 1;
        if val < 64 {
            return Some(total);
        }
        if total > max_len || codes > 128 {
            return None;
        }
    }
}

fn paint(row: &mut [u8], start: usize, end: usize, color: u8) {
    let clamped_end = end.min(row.len());
    if let Some(slice) = row.get_mut(start..clamped_end) {
        slice.fill(color);
    }
}

/// Decodes one 1D-encoded row into `cur` (canonical `0 = white`, `1 = black`).
///
/// Returns `true` when the row ended cleanly, `false` if damaged/truncated.
fn decode_row_1d(reader: &mut BitReader<'_>, cur: &mut [u8]) -> bool {
    let width = cur.len();
    cur.fill(0);
    let mut pos = 0usize;
    let mut color = 0u8;
    let mut codes_in_row = 0usize;
    let max_codes = width.saturating_add(4);

    while pos < width {
        codes_in_row += 1;
        if codes_in_row > max_codes {
            return false;
        }
        let Some(run) = read_run_length(reader, color, width - pos) else {
            return false;
        };
        if run == 0 && pos > 0 {
            return false;
        }
        let next = pos.saturating_add(run);
        if next > width {
            paint(cur, pos, width, color);
            return false;
        }
        paint(cur, pos, next, color);
        pos = next;
        color = 1 - color;
    }
    true
}

/// Finds `b1`: first changing element on `ref_line` strictly to the right of `a0`
/// whose color is opposite to `color`.
fn find_b1(ref_line: &[u8], pos: usize, a0_is_virtual: bool, color: u8) -> usize {
    let width = ref_line.len();
    let target = 1 - color;
    let mut i = if a0_is_virtual { 0 } else { pos.saturating_add(1) };
    while i < width {
        let prev = if i == 0 { 0 } else { ref_line.get(i - 1).copied().unwrap_or(0) };
        let cur = ref_line.get(i).copied().unwrap_or(0);
        if cur == target && prev != cur {
            return i;
        }
        i += 1;
    }
    width
}

/// Finds `b2`: next changing element on `ref_line` strictly to the right of `b1`.
fn find_b2(ref_line: &[u8], b1: usize) -> usize {
    let width = ref_line.len();
    let Some(&b1_color) = ref_line.get(b1) else {
        return width;
    };
    let mut i = b1.saturating_add(1);
    while i < width {
        if ref_line.get(i).copied().unwrap_or(b1_color) != b1_color {
            return i;
        }
        i += 1;
    }
    width
}

/// Decodes one 2D-encoded row into `cur` using `ref_line` (canonical `0 = white`, `1 = black`).
///
/// Returns `true` when the row ended cleanly, `false` if damaged/truncated.
fn decode_row_2d(reader: &mut BitReader<'_>, ref_line: &[u8], cur: &mut [u8]) -> bool {
    let width = cur.len();
    cur.fill(0);
    let mut pos = 0usize;
    let mut a0_is_virtual = true;
    let mut color = 0u8;
    let mut ops = 0usize;
    let max_ops = width.saturating_add(4);

    while pos < width {
        ops += 1;
        if ops > max_ops {
            return false;
        }
        let Some(mode) = read_mode_2d(reader) else {
            return false;
        };
        let b1 = find_b1(ref_line, pos, a0_is_virtual, color);
        match mode {
            Mode2D::Pass => {
                let b2 = find_b2(ref_line, b1);
                if b2 < pos || (!a0_is_virtual && b2 <= pos) {
                    return false;
                }
                paint(cur, pos, b2, color);
                pos = b2;
                a0_is_virtual = false;
            }
            Mode2D::Horizontal => {
                let Some(r1) = read_run_length(reader, color, width - pos) else {
                    return false;
                };
                if r1 == 0 && !a0_is_virtual {
                    return false;
                }
                let a1 = pos.saturating_add(r1);
                if a1 > width {
                    paint(cur, pos, width, color);
                    return false;
                }
                paint(cur, pos, a1, color);
                color = 1 - color;
                let Some(r2) = read_run_length(reader, color, width - a1) else {
                    return false;
                };
                if r2 == 0 && a1 < width {
                    return false;
                }
                let a2 = a1.saturating_add(r2);
                if a2 > width {
                    paint(cur, a1, width, color);
                    return false;
                }
                paint(cur, a1, a2, color);
                color = 1 - color;
                pos = a2;
                a0_is_virtual = false;
            }
            Mode2D::Vertical(delta) => {
                let b1_i = isize::try_from(b1).unwrap_or(isize::MAX);
                let a1_i = b1_i.saturating_add(isize::from(delta));
                let Ok(a1) = usize::try_from(a1_i) else {
                    return false;
                };
                if a1 > width || a1 < pos || (!a0_is_virtual && a1 <= pos) {
                    return false;
                }
                paint(cur, pos, a1, color);
                pos = a1;
                a0_is_virtual = false;
                color = 1 - color;
            }
        }
    }
    true
}

/// Packs canonical pixel values (`0 = white`, `1 = black`) MSB-first into `out`.
fn pack_row(row: &[u8], black_is_1: bool, out: &mut Vec<u8>) {
    let mut byte = 0u8;
    let mut bit_idx = 0u8;
    for &pixel in row {
        let out_bit = if black_is_1 { pixel } else { 1 - pixel };
        if out_bit != 0 {
            byte |= 1u8 << (7 - bit_idx);
        }
        bit_idx += 1;
        if bit_idx == 8 {
            out.push(byte);
            byte = 0;
            bit_idx = 0;
        }
    }
    if bit_idx > 0 {
        out.push(byte);
    }
}

/// Decodes a `CCITTFaxDecode` stream into packed MSB-first 1-bit-per-pixel scanlines.
///
/// Returns `(decoded_bytes, damaged, capped)`.
///
/// Bit polarity follows ISO 32000-1 Table 11:
/// - `black_is_1 == false` (PDF default): `1` = white, `0` = black.
/// - `black_is_1 == true`: `1` = black, `0` = white.
pub(super) fn decode(raw: &[u8], params: CcittParams, max_out: usize) -> (Vec<u8>, bool, bool) {
    if params.columns == 0 || params.columns > MAX_COLUMNS {
        return (Vec::new(), true, false);
    }
    if raw.is_empty() {
        return (Vec::new(), false, false);
    }
    let row_bytes = params.columns.div_ceil(8);
    if max_out < row_bytes {
        return (Vec::new(), false, true);
    }
    let max_rows_by_out = (max_out / row_bytes).min(MAX_ROWS);
    let target_rows =
        if params.rows > 0 { params.rows.min(max_rows_by_out) } else { max_rows_by_out };

    let mut reader = BitReader::new(raw);
    let mut ref_line = vec![0u8; params.columns];
    let mut cur_line = vec![0u8; params.columns];
    let mut out = Vec::new();
    let mut damaged = false;
    let mut capped = false;
    let mut rows_decoded = 0usize;
    let mut consecutive_damaged = 0usize;
    let mut is_first_row = true;

    loop {
        if rows_decoded >= target_rows {
            // Check whether output was capped before the stream naturally ended.
            let hit_row_cap = params.rows == 0 || params.rows > max_rows_by_out;
            if hit_row_cap
                && !reader.is_eof()
                && !matches!(try_consume_eol(&mut reader), EolStatus::Found | EolStatus::Eof)
            {
                capped = true;
            }
            break;
        }
        if params.encoded_byte_align {
            reader.align_byte();
        }
        if reader.is_eof() {
            break;
        }

        // Check EOL / EOFB / RTC markers before decoding the row.
        match try_consume_eol(&mut reader) {
            EolStatus::Eof => break,
            EolStatus::Found => {
                if is_first_row {
                    // A single leading EOL may introduce row 0 in Group 3; two or more mean EOFB/RTC.
                    if consume_trailing_eols(&mut reader) > 0 {
                        break;
                    }
                    if params.k < 0 {
                        // Group 4 does not use leading row EOLs: an EOL starts EOFB.
                        break;
                    }
                } else if params.k < 0 {
                    // Group 4 EOFB (2× EOL).
                    let _ = consume_trailing_eols(&mut reader);
                    break;
                } else if consume_trailing_eols(&mut reader) > 0 || reader.is_eof() {
                    break;
                }
            }
            EolStatus::None => {
                if params.end_of_block && params.k >= 0 && params.end_of_line && !is_first_row {
                    // Expected EOL between rows was missing.
                    damaged = true;
                }
            }
        }
        is_first_row = false;

        if reader.is_eof() {
            break;
        }

        // Choose 1D vs 2D coding for this row.
        let use_1d = if params.k < 0 {
            false
        } else if params.k == 0 {
            true
        } else {
            // Group 3 2D: tag bit `1` = 1D, `0` = 2D.
            match reader.read_bit() {
                Some(1) => true,
                Some(0) => false,
                _ => {
                    if rows_decoded == 0 {
                        damaged = true;
                    }
                    break;
                }
            }
        };

        let before = reader.bit_pos();
        let ok = if use_1d {
            decode_row_1d(&mut reader, &mut cur_line)
        } else {
            decode_row_2d(&mut reader, &ref_line, &mut cur_line)
        };
        let after = reader.bit_pos();

        if ok {
            consecutive_damaged = 0;
            pack_row(&cur_line, params.black_is_1, &mut out);
            std::mem::swap(&mut ref_line, &mut cur_line);
            rows_decoded += 1;
        } else {
            damaged = true;
            // Avoid an infinite zero-progress loop.
            if after == before {
                break;
            }
            consecutive_damaged = consecutive_damaged.saturating_add(1);
            if params.end_of_line && consecutive_damaged <= params.damaged_rows_before_error {
                if !resync_to_eol(&mut reader) {
                    break;
                }
                continue;
            }
            break;
        }
    }

    (out, damaged, capped)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Simple MSB-first bit writer for constructing exact ITU-T T.4/T.6 test streams.
    struct BitWriter {
        out: Vec<u8>,
        cur: u8,
        bits: u8,
    }

    impl BitWriter {
        fn new() -> Self {
            Self { out: Vec::new(), cur: 0, bits: 0 }
        }

        fn write_bits(&mut self, val: u16, len: u8) {
            for i in (0..len).rev() {
                let bit = (val >> i) & 1;
                self.cur = (self.cur << 1) | u8::try_from(bit).unwrap_or(0);
                self.bits += 1;
                if self.bits == 8 {
                    self.out.push(self.cur);
                    self.cur = 0;
                    self.bits = 0;
                }
            }
        }

        fn write_eol(&mut self) {
            self.write_bits(0b0000_0000_0001, 12);
        }

        fn align_byte(&mut self) {
            if self.bits > 0 {
                self.out.push(self.cur << (8 - self.bits));
                self.cur = 0;
                self.bits = 0;
            }
        }

        fn finish(mut self) -> Vec<u8> {
            self.align_byte();
            self.out
        }

        fn write_run(&mut self, mut len: usize, color: u8) {
            let (term, makeup) =
                if color == 0 { (WHITE_TERM, WHITE_MAKEUP) } else { (BLACK_TERM, BLACK_MAKEUP) };
            while len >= 64 {
                let best = COMMON_MAKEUP
                    .iter()
                    .chain(makeup.iter())
                    .filter(|e| usize::from(e.val) <= len)
                    .max_by_key(|e| e.val);
                if let Some(entry) = best {
                    self.write_bits(entry.bits, entry.len);
                    len -= usize::from(entry.val);
                } else {
                    break;
                }
            }
            if let Some(entry) = term.iter().find(|e| usize::from(e.val) == len) {
                self.write_bits(entry.bits, entry.len);
            }
        }

        fn write_1d_row(&mut self, pixels: &[u8]) {
            let mut pos = 0usize;
            let mut color = 0u8;
            while pos < pixels.len() {
                let start = pos;
                while pos < pixels.len() && pixels.get(pos).copied().unwrap_or(0) == color {
                    pos += 1;
                }
                self.write_run(pos - start, color);
                color = 1 - color;
            }
        }

        fn write_2d_row(&mut self, ref_line: &[u8], cur: &[u8]) {
            let width = cur.len();
            let mut pos = 0usize;
            let mut a0_is_virtual = true;
            let mut color = 0u8;
            while pos < width {
                let mut a1 = if a0_is_virtual { 0 } else { pos };
                while a1 < width && cur.get(a1).copied().unwrap_or(0) == color {
                    a1 += 1;
                }
                let b1 = find_b1(ref_line, pos, a0_is_virtual, color);
                let b2 = find_b2(ref_line, b1);
                if b2 < a1 {
                    // Pass mode: 0001
                    self.write_bits(0b0001, 4);
                    pos = b2;
                    a0_is_virtual = false;
                } else {
                    let diff = isize::try_from(a1).unwrap_or(0) - isize::try_from(b1).unwrap_or(0);
                    if (-3..=3).contains(&diff) {
                        let (bits, len) = match diff {
                            0 => (0b1, 1),
                            1 => (0b011, 3),
                            -1 => (0b010, 3),
                            2 => (0b0000_11, 6),
                            -2 => (0b0000_10, 6),
                            3 => (0b0000_011, 7),
                            _ => (0b0000_010, 7),
                        };
                        self.write_bits(bits, len);
                        pos = a1;
                        a0_is_virtual = false;
                        color = 1 - color;
                    } else {
                        // Horizontal mode: 001 + r1 + r2
                        self.write_bits(0b001, 3);
                        let r1 = a1 - pos;
                        self.write_run(r1, color);
                        let mut a2 = a1;
                        let other = 1 - color;
                        while a2 < width && cur.get(a2).copied().unwrap_or(0) == other {
                            a2 += 1;
                        }
                        self.write_run(a2 - a1, other);
                        pos = a2;
                        a0_is_virtual = false;
                    }
                }
            }
        }
    }

    fn unpack_row(bytes: &[u8], width: usize, black_is_1: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(width);
        for i in 0..width {
            let b = bytes.get(i / 8).copied().unwrap_or(0);
            let bit = (b >> (7 - (i % 8))) & 1;
            out.push(if black_is_1 { bit } else { 1 - bit });
        }
        out
    }

    fn assert_prefix_free(name: &str, tables: &[&[Code]]) {
        let all: Vec<Code> = tables.iter().flat_map(|t| t.iter().copied()).collect();
        for (i, a) in all.iter().enumerate() {
            for (j, b) in all.iter().enumerate() {
                if i == j {
                    continue;
                }
                if a.len <= b.len {
                    let prefix = b.bits >> (b.len - a.len);
                    assert_ne!(
                        a.bits, prefix,
                        "{name}: code ({:b}/{} -> {}) is a prefix of ({:b}/{} -> {})",
                        a.bits, a.len, a.val, b.bits, b.len, b.val
                    );
                }
            }
        }
    }

    #[test]
    fn huffman_tables_are_prefix_free() {
        assert_prefix_free("white", &[WHITE_TERM, WHITE_MAKEUP, COMMON_MAKEUP]);
        assert_prefix_free("black", &[BLACK_TERM, BLACK_MAKEUP, COMMON_MAKEUP]);
        assert_prefix_free("mode2d", &[MODE_2D]);
        // Also ensure EOL prefix (11 zeros) cannot match any code.
        for (name, tables) in [
            ("white", [WHITE_TERM, WHITE_MAKEUP, COMMON_MAKEUP].as_slice()),
            ("black", [BLACK_TERM, BLACK_MAKEUP, COMMON_MAKEUP].as_slice()),
            ("mode2d", [MODE_2D].as_slice()),
        ] {
            for table in tables {
                for entry in *table {
                    assert!(
                        entry.bits != 0,
                        "{name}: code val {} is all zeros (collides with EOL)",
                        entry.val
                    );
                }
            }
        }
    }

    #[test]
    fn group4_solid_and_checker_roundtrip() {
        let width = 16usize;
        let rows: Vec<Vec<u8>> = vec![
            vec![0; width],
            vec![1; width],
            vec![0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1],
            vec![1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0, 1, 0],
            vec![0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 1, 1, 0],
        ];
        let mut bw = BitWriter::new();
        let mut prev = vec![0u8; width];
        for r in &rows {
            bw.write_2d_row(&prev, r);
            prev.clone_from(r);
        }
        bw.write_eol();
        bw.write_eol();
        let encoded = bw.finish();

        let params = CcittParams {
            k: -1,
            columns: width,
            rows: rows.len(),
            end_of_block: true,
            black_is_1: true,
            ..CcittParams::default()
        };
        let (decoded, damaged, capped) = decode(&encoded, params, 1024);
        assert!(!damaged && !capped);
        assert_eq!(decoded.len(), rows.len() * 2);
        for (idx, expected) in rows.iter().enumerate() {
            let slice = decoded.get(idx * 2..idx * 2 + 2).unwrap_or(&[]);
            assert_eq!(&unpack_row(slice, width, true), expected, "row {idx}");
        }
    }

    #[test]
    fn group3_1d_with_eol_and_byte_align() {
        let width = 12usize;
        let rows: Vec<Vec<u8>> = vec![
            vec![0, 0, 0, 1, 1, 1, 0, 0, 0, 1, 1, 1],
            vec![1, 1, 1, 0, 0, 0, 1, 1, 1, 0, 0, 0],
        ];
        let mut bw = BitWriter::new();
        for r in &rows {
            bw.align_byte();
            bw.write_eol();
            bw.write_1d_row(r);
        }
        bw.align_byte();
        for _ in 0..6 {
            bw.write_eol();
        }
        let encoded = bw.finish();

        let params = CcittParams {
            k: 0,
            end_of_line: true,
            encoded_byte_align: true,
            columns: width,
            rows: 0,
            end_of_block: true,
            black_is_1: false,
            ..CcittParams::default()
        };
        let (decoded, damaged, capped) = decode(&encoded, params, 1024);
        assert!(!damaged && !capped);
        assert_eq!(decoded.len(), rows.len() * 2);
        for (idx, expected) in rows.iter().enumerate() {
            let slice = decoded.get(idx * 2..idx * 2 + 2).unwrap_or(&[]);
            assert_eq!(&unpack_row(slice, width, false), expected, "row {idx}");
        }
    }

    #[test]
    fn group3_2d_k2_roundtrip() {
        let width = 16usize;
        let rows: Vec<Vec<u8>> = vec![
            vec![0, 0, 1, 1, 1, 0, 0, 0, 1, 1, 0, 0, 0, 0, 1, 1],
            vec![0, 0, 0, 1, 1, 1, 0, 0, 1, 1, 1, 0, 0, 0, 1, 1],
            vec![1, 1, 1, 1, 0, 0, 0, 0, 1, 1, 1, 1, 0, 0, 0, 0],
            vec![1, 1, 1, 0, 0, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0],
        ];
        let mut bw = BitWriter::new();
        let mut prev = vec![0u8; width];
        for (idx, r) in rows.iter().enumerate() {
            bw.write_eol();
            if idx % 2 == 0 {
                bw.write_bits(1, 1);
                bw.write_1d_row(r);
            } else {
                bw.write_bits(0, 1);
                bw.write_2d_row(&prev, r);
            }
            prev.clone_from(r);
        }
        for _ in 0..6 {
            bw.write_eol();
        }
        let encoded = bw.finish();

        let params = CcittParams {
            k: 2,
            end_of_line: true,
            columns: width,
            rows: 0,
            end_of_block: true,
            black_is_1: true,
            ..CcittParams::default()
        };
        let (decoded, damaged, capped) = decode(&encoded, params, 1024);
        assert!(!damaged && !capped);
        assert_eq!(decoded.len(), rows.len() * 2);
        for (idx, expected) in rows.iter().enumerate() {
            let slice = decoded.get(idx * 2..idx * 2 + 2).unwrap_or(&[]);
            assert_eq!(&unpack_row(slice, width, true), expected, "row {idx}");
        }
    }

    #[test]
    fn black_is_1_inverts_output_bits() {
        let row = vec![0u8, 0, 1, 1, 0, 1, 0, 1];
        let mut bw = BitWriter::new();
        bw.write_1d_row(&row);
        let encoded = bw.finish();

        let p_true = CcittParams {
            k: 0,
            columns: 8,
            rows: 1,
            end_of_block: false,
            black_is_1: true,
            ..CcittParams::default()
        };
        let p_false = CcittParams { black_is_1: false, ..p_true };
        let (d_true, dmg1, _) = decode(&encoded, p_true, 64);
        let (d_false, dmg2, _) = decode(&encoded, p_false, 64);
        assert!(!dmg1 && !dmg2);
        assert_eq!(d_true, vec![0b0011_0101]);
        assert_eq!(d_false, vec![0b1100_1010]);
    }

    #[test]
    fn max_out_caps_output() {
        let width = 8usize;
        let mut bw = BitWriter::new();
        let row = vec![0u8; width];
        for _ in 0..20 {
            bw.write_1d_row(&row);
        }
        let encoded = bw.finish();

        let params = CcittParams {
            k: 0,
            columns: width,
            rows: 0,
            end_of_block: false,
            ..CcittParams::default()
        };
        let (decoded, damaged, capped) = decode(&encoded, params, 5);
        assert!(!damaged);
        assert!(capped);
        assert_eq!(decoded.len(), 5);
    }

    #[test]
    fn long_white_run_uses_extended_makeup() {
        let width = 2600usize;
        let mut row = vec![0u8; width];
        if let Some(last) = row.get_mut(width - 1) {
            *last = 1;
        }
        let mut bw = BitWriter::new();
        bw.write_1d_row(&row);
        let encoded = bw.finish();

        let params = CcittParams {
            k: 0,
            columns: width,
            rows: 1,
            end_of_block: false,
            black_is_1: true,
            ..CcittParams::default()
        };
        let (decoded, damaged, capped) = decode(&encoded, params, 1024);
        assert!(!damaged && !capped);
        assert_eq!(decoded.len(), width.div_ceil(8));
        assert_eq!(unpack_row(&decoded, width, true), row);
    }

    #[test]
    fn hostile_and_invalid_inputs_never_panic_or_loop() {
        // Invalid widths.
        for cols in [0, 32_769, usize::MAX] {
            let params = CcittParams { columns: cols, ..CcittParams::default() };
            let (d, damaged, capped) = decode(&[0xff; 16], params, 1024);
            assert!(d.is_empty() && damaged && !capped);
        }
        // All-zero, all-FF, and pseudo-random inputs across G4, G3-1D, G3-2D.
        let zeros = vec![0u8; 512];
        let ones = vec![0xffu8; 512];
        let mut junk = Vec::with_capacity(512);
        let mut x = 0x1234_5678u32;
        for _ in 0..512 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            junk.push(x.to_be_bytes().first().copied().unwrap_or(0));
        }
        for k in [-1, 0, 2] {
            for eol in [false, true] {
                for align in [false, true] {
                    let params = CcittParams {
                        k,
                        end_of_line: eol,
                        encoded_byte_align: align,
                        columns: 64,
                        rows: 0,
                        end_of_block: true,
                        black_is_1: false,
                        damaged_rows_before_error: 2,
                    };
                    for input in [zeros.as_slice(), ones.as_slice(), junk.as_slice()] {
                        let (d, _, _) = decode(input, params, 2048);
                        assert!(d.len() <= 2048);
                    }
                }
            }
        }
    }
}
