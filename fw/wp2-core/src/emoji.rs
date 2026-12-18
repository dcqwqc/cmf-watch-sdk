//! Emoji pack (docs/emoji.md): a font in the stock `emoji28.font` format that the stub takes into `EMOJI_SLOT`
//! and the stock text font then draws its emoji from. The stock reader trusts the file and the font opens at every
//! boot, so a bad pack would take the watch down at each start: every rule here guards the stock reader.
//!
//! ```text
//! header  u32 0, u32 count, 8 zero bytes
//! index   count x {u32 code point, u16 w, u16 h, u32 offset from the file start, u16 advance, u16 y}, ascending
//! pixels  w * h * 3 bytes per glyph, each `alpha << 18 | red << 12 | green << 6 | blue` (6 bits each), LE
//! ```

pub const HEAD: u32 = 16;
pub const ENTRY: u32 = 16;
/// Every glyph is 30 x 30, as the stock ones: the reader sizes its cache slots from the glyphs' sizes with a
/// heuristic that a bigger one could overflow.
pub const SIDE: u16 = 30;
pub const GLYPH: u32 = SIDE as u32 * SIDE as u32 * 3;
/// The index sits in RAM (16 B per glyph) from a small stock heap; 1024 is 16 KiB.
pub const MAX_COUNT: u32 = 1024;
pub const MAX_SIZE: u32 = HEAD + MAX_COUNT * (ENTRY + GLYPH);

/// Checks a pack as it streams by: `feed` the bytes after the header in order, in chunks that are whole entries
/// (multiples of ENTRY; the last may be short), then `ok`.
pub struct Check {
    size: u32,
    index_end: u32,
    off: u32,
    prev: u32,
    ok: bool,
}

impl Check {
    /// From the 16-byte header and the file's size.
    pub fn new(head: &[u8; HEAD as usize], size: u32) -> Check {
        let word = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap());
        let count = word(4);
        let ok = word(0) == 0
            && word(8) == 0
            && word(12) == 0
            && (1..=MAX_COUNT).contains(&count)
            && size <= MAX_SIZE
            && size >= HEAD + count * (ENTRY + GLYPH);
        Check { size, index_end: HEAD + count.min(MAX_COUNT) * ENTRY, off: HEAD, prev: 0, ok }
    }

    pub fn feed(&mut self, chunk: &[u8]) {
        let mut at = 0;
        while self.ok && self.off < self.index_end && at < chunk.len() {
            // an entry across chunks: the caller broke the contract
            self.ok = chunk.get(at..at + ENTRY as usize).is_some_and(|e| self.entry(e));
            at += ENTRY as usize;
            self.off += ENTRY;
        }
        self.off = self.off.saturating_add(chunk.len().saturating_sub(at) as u32);
    }

    fn entry(&mut self, e: &[u8]) -> bool {
        let cp = u32::from_le_bytes(e[0..4].try_into().unwrap());
        let w = u16::from_le_bytes(e[4..6].try_into().unwrap());
        let h = u16::from_le_bytes(e[6..8].try_into().unwrap());
        let offset = u32::from_le_bytes(e[8..12].try_into().unwrap());
        let good = cp > self.prev
            && cp <= 0x10FFFF
            && w == SIDE
            && h == SIDE
            && offset >= self.index_end
            && offset.checked_add(GLYPH).is_some_and(|end| end <= self.size);
        self.prev = cp;
        good
    }

    /// The whole file went by and every rule held.
    pub fn ok(&self) -> bool {
        self.ok && self.off == self.size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(cps: &[u32]) -> Vec<u8> {
        let n = cps.len() as u32;
        let mut out = Vec::new();
        out.extend(0u32.to_le_bytes());
        out.extend(n.to_le_bytes());
        out.extend([0; 8]);
        for (i, cp) in cps.iter().enumerate() {
            out.extend(cp.to_le_bytes());
            out.extend(SIDE.to_le_bytes());
            out.extend(SIDE.to_le_bytes());
            out.extend((HEAD + n * ENTRY + i as u32 * GLYPH).to_le_bytes());
            out.extend(33u16.to_le_bytes());
            out.extend(7u16.to_le_bytes());
        }
        out.resize((HEAD + n * (ENTRY + GLYPH)) as usize, 0xAB);
        out
    }

    fn check(data: &[u8], chunk: usize) -> bool {
        let mut c = Check::new(data[..16].try_into().unwrap(), data.len() as u32);
        for part in data[16..].chunks(chunk) {
            c.feed(part);
        }
        c.ok()
    }

    #[test]
    fn takes_a_good_pack_in_any_whole_entry_chunking() {
        let data = pack(&[0x1F308, 0x1F339, 0x1F600]);
        for chunk in [16, 32, 0x200, 1 << 20] {
            assert!(check(&data, chunk), "chunk {chunk}");
        }
    }

    #[test]
    fn refuses_what_would_hurt_the_stock_reader() {
        let good = pack(&[0x1F308, 0x1F339]);
        let mut bad = Vec::new();
        let mut set = |at: usize, bytes: &[u8]| {
            let mut d = good.clone();
            d[at..at + bytes.len()].copy_from_slice(bytes);
            bad.push(d);
        };
        set(0, &[1]); // header word 0
        set(4, &0u32.to_le_bytes()); // no glyphs
        set(4, &3u32.to_le_bytes()); // more glyphs than the file holds
        set(16 + 4, &31u16.to_le_bytes()); // width
        set(16 + 6, &29u16.to_le_bytes()); // height
        set(16 + 8, &0u32.to_le_bytes()); // pixels inside the index
        set(32 + 8, &(good.len() as u32 - GLYPH + 1).to_le_bytes()); // pixels past the end
        set(32 + 8, &u32::MAX.to_le_bytes()); // offset overflow
        set(32, &0x1F308u32.to_le_bytes()); // not ascending
        set(16, &0x110000u32.to_le_bytes()); // not a code point
        for (i, d) in bad.iter().enumerate() {
            assert!(!check(d, 0x200), "case {i}");
        }
        assert!(!check(&good[..good.len() - 1], 0x200), "short file");
        let mut long = good.clone();
        long.push(0);
        assert!(check(&long, 0x200), "trailing bytes are harmless");
    }

    #[test]
    fn refuses_a_count_over_the_limit_and_a_split_entry() {
        let mut head: [u8; 16] = pack(&[0x1F308])[..16].try_into().unwrap();
        head[4..8].copy_from_slice(&(MAX_COUNT + 1).to_le_bytes());
        assert!(!Check::new(&head, MAX_SIZE).ok());
        let data = pack(&[0x1F308, 0x1F339]);
        assert!(!check(&data, 24));
    }
}
