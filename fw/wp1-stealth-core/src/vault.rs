//! Standalone Offline Vault (`OFV1`) single-blob format for `/NOR:/WP1Dnn.DAT` (up to 64 KiB)
//! + VaultNavigator (deck switching, card navigation, smooth auto-scroll for tall formula strips).
//!
//! Layout inside `/NOR:/WP1Dnn.DAT` (single atomic buffer, zero filesystem fragmentation):
//! ```text
//! Offset 0..16:  VaultHeader (magic="OFV1", version=1, deck_count, card_count, flags, crc32_of_rest)
//! Offset 16..:   DeckEntry[deck_count] (32 B each)
//!                CardEntry[card_count] (24 B each)
//!                Blob payloads concatenated directly after CardEntry[] (blob_offset relative to 0!)
//! ```

use crate::fsm::SCREEN_H;

pub const VAULT_MAGIC: [u8; 4] = *b"OFV1";
pub const VAULT_VERSION: u16 = 1;
pub const VAULT_HEADER_LEN: usize = 16;
pub const DECK_ENTRY_LEN: usize = 32;
pub const CARD_ENTRY_LEN: usize = 24;
pub const VAULT_MAX_BYTES: usize = 65_536; // matches Wp1Api::STORE_MAX

pub const CARD_FLAG_AUTOSCROLL: u8 = 1 << 0;
pub const CARD_FLAG_PINNED_PHOTO: u8 = 1 << 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum CardKind {
    Rle1Bit = 2,
    Rle2Bit = 3,
    Pal4 = 4,
}

impl CardKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            2 => Some(Self::Rle1Bit),
            3 => Some(Self::Rle2Bit),
            4 => Some(Self::Pal4),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckEntry {
    pub deck_id: u16,
    pub first_card: u16,
    pub card_count: u16,
    pub title: [u8; 24],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardEntry {
    pub card_id: u16,
    pub deck_id: u16,
    pub kind: CardKind,
    pub flags: u8,
    pub width: u16,
    pub height: u16,
    pub blob_offset: u32,
    pub blob_len: u32,
    pub blob_crc32: u32,
}

pub fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Zero-copy view over a complete `OFV1` vault buffer in RAM.
pub struct VaultView<'a> {
    pub deck_count: u16,
    pub card_count: u16,
    pub flags: u16,
    raw: &'a [u8],
}

impl<'a> VaultView<'a> {
    pub fn parse(raw: &'a [u8]) -> Option<Self> {
        if raw.len() < VAULT_HEADER_LEN || raw[0..4] != VAULT_MAGIC {
            return None;
        }
        let ver = u16::from_le_bytes([raw[4], raw[5]]);
        if ver != VAULT_VERSION {
            return None;
        }
        let deck_count = u16::from_le_bytes([raw[6], raw[7]]);
        let card_count = u16::from_le_bytes([raw[8], raw[9]]);
        let flags = u16::from_le_bytes([raw[10], raw[11]]);
        let expected_crc = u32::from_le_bytes([raw[12], raw[13], raw[14], raw[15]]);
        let meta_end = VAULT_HEADER_LEN
            .checked_add((deck_count as usize).checked_mul(DECK_ENTRY_LEN)?)?
            .checked_add((card_count as usize).checked_mul(CARD_ENTRY_LEN)?)?;
        if raw.len() < meta_end {
            return None;
        }
        if crc32_ieee(&raw[VAULT_HEADER_LEN..]) != expected_crc {
            return None;
        }
        Some(Self { deck_count, card_count, flags, raw })
    }

    pub fn deck(&self, idx: u16) -> Option<DeckEntry> {
        if idx >= self.deck_count {
            return None;
        }
        let off = VAULT_HEADER_LEN + (idx as usize) * DECK_ENTRY_LEN;
        let s = &self.raw[off..off + DECK_ENTRY_LEN];
        let mut title = [0u8; 24];
        title.copy_from_slice(&s[8..32]);
        Some(DeckEntry {
            deck_id: u16::from_le_bytes([s[0], s[1]]),
            first_card: u16::from_le_bytes([s[2], s[3]]),
            card_count: u16::from_le_bytes([s[4], s[5]]),
            title,
        })
    }

    pub fn card(&self, idx: u16) -> Option<CardEntry> {
        if idx >= self.card_count {
            return None;
        }
        let base = VAULT_HEADER_LEN + (self.deck_count as usize) * DECK_ENTRY_LEN;
        let off = base + (idx as usize) * CARD_ENTRY_LEN;
        let s = &self.raw[off..off + CARD_ENTRY_LEN];
        Some(CardEntry {
            card_id: u16::from_le_bytes([s[0], s[1]]),
            deck_id: u16::from_le_bytes([s[2], s[3]]),
            kind: CardKind::from_u8(s[4])?,
            flags: s[5],
            width: u16::from_le_bytes([s[6], s[7]]),
            height: u16::from_le_bytes([s[8], s[9]]),
            blob_offset: u32::from_le_bytes([s[10], s[11], s[12], s[13]]),
            blob_len: u32::from_le_bytes([s[14], s[15], s[16], s[17]]),
            blob_crc32: u32::from_le_bytes([s[18], s[19], s[20], s[21]]),
        })
    }

    pub fn card_blob(&self, c: &CardEntry) -> Option<&'a [u8]> {
        let start = c.blob_offset as usize;
        let end = start.checked_add(c.blob_len as usize)?;
        self.raw.get(start..end)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct VaultNav {
    pub deck_idx: u16,
    pub card_in_deck: u16,
    pub scroll_y: u16,
    pub autoscroll: bool,
    pub scroll_px_per_sec: u16,
    scroll_accum_ms: u32,
}

impl VaultNav {
    pub const fn new() -> Self {
        Self {
            deck_idx: 0,
            card_in_deck: 0,
            scroll_y: 0,
            autoscroll: false,
            scroll_px_per_sec: 22,
            scroll_accum_ms: 0,
        }
    }

    pub fn clamp_to(&mut self, v: &VaultView<'_>) {
        if v.deck_count == 0 {
            self.deck_idx = 0;
            self.card_in_deck = 0;
            return;
        }
        if self.deck_idx >= v.deck_count {
            self.deck_idx = 0;
        }
        if let Some(d) = v.deck(self.deck_idx) {
            if d.card_count == 0 || self.card_in_deck >= d.card_count {
                self.card_in_deck = 0;
            }
        }
        self.scroll_y = 0;
        self.autoscroll = false;
    }

    pub fn current(&self, v: &VaultView<'_>) -> Option<(DeckEntry, CardEntry)> {
        let d = v.deck(self.deck_idx)?;
        if d.card_count == 0 {
            return None;
        }
        let c = v.card(d.first_card + self.card_in_deck.min(d.card_count - 1))?;
        Some((d, c))
    }

    /// Single micro-tap: toggles pause/resume on tall strips, or jumps to next flashcard.
    pub fn on_single_tap(&mut self, v: &VaultView<'_>) -> bool {
        if let Some((_, c)) = self.current(v) {
            if (c.height as i32) > SCREEN_H && (c.flags & CARD_FLAG_AUTOSCROLL) != 0 {
                self.autoscroll = !self.autoscroll;
                return true;
            }
        }
        self.next_card(v);
        false
    }

    pub fn next_card(&mut self, v: &VaultView<'_>) {
        if let Some(d) = v.deck(self.deck_idx) {
            if d.card_count > 0 {
                self.card_in_deck = (self.card_in_deck + 1) % d.card_count;
                self.scroll_y = 0;
                self.autoscroll = false;
            }
        }
    }

    pub fn prev_card(&mut self, v: &VaultView<'_>) {
        if let Some(d) = v.deck(self.deck_idx) {
            if d.card_count > 0 {
                self.card_in_deck = if self.card_in_deck == 0 { d.card_count - 1 } else { self.card_in_deck - 1 };
                self.scroll_y = 0;
                self.autoscroll = false;
            }
        }
    }

    pub fn next_deck(&mut self, v: &VaultView<'_>) {
        if v.deck_count > 0 {
            self.deck_idx = (self.deck_idx + 1) % v.deck_count;
            self.card_in_deck = 0;
            self.scroll_y = 0;
            self.autoscroll = false;
        }
    }

    pub fn tick_autoscroll(&mut self, v: &VaultView<'_>, dt_ms: u32) -> bool {
        if !self.autoscroll {
            return false;
        }
        let max_scroll = match self.current(v) {
            Some((_, c)) if (c.height as i32) > SCREEN_H => (c.height as i32 - SCREEN_H) as u16,
            _ => {
                self.autoscroll = false;
                return false;
            }
        };
        self.scroll_accum_ms += dt_ms;
        let step_ms = 1000 / (self.scroll_px_per_sec.max(1) as u32);
        if self.scroll_accum_ms >= step_ms {
            let px = (self.scroll_accum_ms / step_ms) as u16;
            self.scroll_accum_ms %= step_ms;
            let next_y = self.scroll_y.saturating_add(px).min(max_scroll);
            if next_y != self.scroll_y {
                self.scroll_y = next_y;
                if self.scroll_y >= max_scroll {
                    self.autoscroll = false;
                }
                return true;
            }
        }
        false
    }
}
