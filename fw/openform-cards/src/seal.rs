use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce, Tag};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};

pub const SEALED: u8 = 0xD0;
pub const TAG: usize = 16;
pub const HEAD: usize = 5;
pub const OVERHEAD: usize = HEAD + TAG;
pub const CODE: usize = 20;
pub const SALT: usize = 16;
pub const STATE: usize = 84;
const RX_STEP: u32 = 256;
const TX_STEP: u32 = 4096;
const MAGIC: [u8; 4] = *b"OFL1";
const INFO_DOWN: &[u8] = b"openform micro-surface link 1 down";
const INFO_UP: &[u8] = b"openform micro-surface link 1 up";
const PAIR: &[u8] = b"openform micro-surface pair 1";

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum Trust {
    Unpaired,
    Paired,
    Damaged,
}

pub struct Link {
    pub trust: Trust,
    pub key_seen: bool,
    down: [u8; 32],
    up: [u8; 32],
    rx_next: u32,
    tx_next: u32,
    rx_floor: u32,
    tx_floor: u32,
}

fn nonce(counter: u32) -> Nonce {
    let mut n = [0; 12];
    n[8..].copy_from_slice(&counter.to_le_bytes());
    Nonce::from(n)
}

fn cipher(key: &[u8; 32]) -> ChaCha20Poly1305 {
    ChaCha20Poly1305::new(&Key::from(*key))
}

fn digest(bytes: &[u8]) -> [u8; 4] {
    let sum = Sha256::digest(bytes);
    [sum[0], sum[1], sum[2], sum[3]]
}

impl Default for Link {
    fn default() -> Link {
        Link::new()
    }
}

impl Link {
    pub const fn new() -> Link {
        Link {
            trust: Trust::Unpaired,
            key_seen: false,
            down: [0; 32],
            up: [0; 32],
            rx_next: 0,
            tx_next: 0,
            rx_floor: 0,
            tx_floor: 0,
        }
    }

    pub fn load(bytes: &[u8]) -> Link {
        let mut link = Link::new();
        if bytes.iter().all(|&b| b == 0) {
            return link;
        }
        link.trust = Trust::Damaged;
        if bytes.len() != STATE || bytes[..4] != MAGIC || digest(&bytes[..STATE - 4]) != bytes[STATE - 4..] {
            return link;
        }
        let u = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        link.trust = Trust::Paired;
        link.key_seen = bytes[4] & 1 != 0;
        link.down.copy_from_slice(&bytes[8..40]);
        link.up.copy_from_slice(&bytes[40..72]);
        (link.rx_floor, link.tx_floor) = (u(72), u(76));
        (link.rx_next, link.tx_next) = (link.rx_floor, link.tx_floor);
        link
    }

    fn state(&self) -> [u8; STATE] {
        let mut out = [0; STATE];
        out[..4].copy_from_slice(&MAGIC);
        out[4] = self.key_seen as u8;
        out[8..40].copy_from_slice(&self.down);
        out[40..72].copy_from_slice(&self.up);
        out[72..76].copy_from_slice(&self.rx_floor.to_le_bytes());
        out[76..80].copy_from_slice(&self.tx_floor.to_le_bytes());
        let sum = digest(&out[..STATE - 4]);
        out[STATE - 4..].copy_from_slice(&sum);
        out
    }

    pub fn reserve(&mut self, save: &mut dyn FnMut(&[u8]) -> bool) -> bool {
        let old = (self.rx_floor, self.tx_floor);
        self.rx_floor = self.rx_next.saturating_add(RX_STEP);
        self.tx_floor = self.tx_next.saturating_add(TX_STEP);
        let ok = save(&self.state());
        if !ok {
            (self.rx_floor, self.tx_floor) = old;
        }
        ok
    }

    pub fn pair(code: &[u8; CODE], salt: &[u8], proof: &[u8]) -> Option<Link> {
        let mut link = Link::new();
        let kdf = Hkdf::<Sha256>::new(Some(salt), code);
        kdf.expand(INFO_DOWN, &mut link.down).ok()?;
        kdf.expand(INFO_UP, &mut link.up).ok()?;
        let tag = Tag::try_from(proof).ok()?;
        cipher(&link.down).decrypt_inout_detached(&nonce(0), PAIR, (&mut [][..]).into(), &tag).ok()?;
        link.trust = Trust::Paired;
        (link.rx_next, link.tx_next) = (1, 1);
        Some(link)
    }

    pub fn expects(&self) -> u32 {
        self.rx_next
    }

    pub fn open<'a>(
        &mut self,
        message: &[u8],
        out: &'a mut [u8; crate::MAILBOX],
        save: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Option<&'a [u8]> {
        if self.trust != Trust::Paired || message.len() < OVERHEAD || message.len() > out.len() || message[0] != SEALED {
            return None;
        }
        let counter = u32::from_le_bytes([message[1], message[2], message[3], message[4]]);
        let next = counter.checked_add(1)?;
        if counter < self.rx_next {
            return None;
        }
        let (body, tag) = message[HEAD..].split_at(message.len() - OVERHEAD);
        let plain = &mut out[..body.len()];
        plain.copy_from_slice(body);
        let tag = Tag::try_from(tag).ok()?;
        cipher(&self.down)
            .decrypt_inout_detached(&nonce(counter), &message[..HEAD], (&mut *plain).into(), &tag)
            .ok()?;
        let before = self.rx_next;
        self.rx_next = next;
        if next > self.rx_floor && !self.reserve(save) {
            self.rx_next = before;
            return None;
        }
        Some(plain)
    }

    pub fn seal(&mut self, plain: &[u8], out: &mut [u8], save: &mut dyn FnMut(&[u8]) -> bool) -> Option<usize> {
        let size = plain.len() + OVERHEAD;
        if self.trust != Trust::Paired || size > out.len() {
            return None;
        }
        let counter = self.tx_next;
        let next = counter.checked_add(1)?;
        if next > self.tx_floor && !self.reserve(save) {
            return None;
        }
        self.tx_next = next;
        out[0] = SEALED;
        out[1..HEAD].copy_from_slice(&counter.to_le_bytes());
        let (head, rest) = out[..size].split_at_mut(HEAD);
        let (body, tag) = rest.split_at_mut(plain.len());
        body.copy_from_slice(plain);
        tag.copy_from_slice(&cipher(&self.up).encrypt_inout_detached(&nonce(counter), head, body.into()).ok()?);
        Some(size)
    }
}
