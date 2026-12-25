use crate::deck::{Deck, Event, DOWN, UP};
use crate::packet::{self, KEY, OUT_ACTION, OUT_ALIVE, OUT_DECLARE, OUT_UNPAIRED};
use crate::pad::Pad;
use crate::profile::{Shape, APP_VERSION, WATCH};
use crate::raster::Surface;
use crate::seal::{Link, Trust, CODE, OVERHEAD, SEALED};
use crate::MAILBOX;

pub const IN_DECLARE: u8 = 0xE0;
pub const IN_PAIR: u8 = 0xE1;
pub const IN_UNPAIR: u8 = 0xE2;
pub const KEY_SHORT_UP: u32 = 0x0400_0001;
const DOUBLE_MS: u32 = 450;
const ERASE_MS: u32 = 5000;
const PAD_MS: u32 = 180_000;
const UPLINK: usize = 60;
const BUZZ: u8 = 160;
const TRIES: u8 = 5;

pub trait Host {
    fn send(&mut self, bytes: &[u8]) -> bool;
    fn save(&mut self, state: &[u8]) -> bool;
    fn erase(&mut self);
    fn buzz(&mut self, strength: u8);
    fn battery(&mut self) -> (u8, u8);
    fn firmware(&mut self) -> [u8; 4];
}

pub struct Port {
    pub deck: Deck,
    link: Link,
    pad: Pad,
    pad_ms: u32,
    tries: u8,
    seq: u8,
    key: Option<Event>,
    key_ms: u32,
    hold: Option<(i32, i32)>,
    hold_ms: u32,
}

impl Port {
    pub fn new(state: &[u8]) -> Port {
        let mut port = Port {
            deck: Deck::new(WATCH),
            link: Link::load(state),
            pad: Pad::CLOSED,
            pad_ms: 0,
            tries: 0,
            seq: 0,
            key: None,
            key_ms: 0,
            hold: None,
            hold_ms: 0,
        };
        port.trust_changed();
        port
    }

    fn trust_changed(&mut self) {
        self.deck.wipe();
        self.deck.welcome = self.link.trust != Trust::Paired;
        self.deck.profile.inputs = WATCH.inputs | if self.link.key_seen { KEY } else { 0 };
        self.pad = Pad::CLOSED;
        self.key = None;
        self.hold = None;
    }

    fn send(&mut self, host: &mut dyn Host, frame: &mut [u8]) -> bool {
        frame[1] = self.seq;
        self.seq = self.seq.wrapping_add(1);
        match self.link.trust {
            Trust::Unpaired => host.send(frame),
            Trust::Damaged => false,
            Trust::Paired => {
                let mut out = [0; UPLINK];
                let size = self.link.seal(frame, &mut out, &mut |state| host.save(state));
                size.is_some_and(|n| host.send(&out[..n]))
            }
        }
    }

    pub fn alive(&mut self, host: &mut dyn Host) -> bool {
        let mut frame = [OUT_ALIVE, 0, self.deck.count(), 0, 0, 0, 0];
        frame[3..].copy_from_slice(&self.link.expects().to_le_bytes());
        let up = self.send(host, &mut frame);
        self.deck.set_link(up)
    }

    fn declare(&mut self, host: &mut dyn Host) -> bool {
        let p = self.deck.profile;
        let (shape, corner) = match p.shape {
            Shape::Absent => (0, 0),
            Shape::Rect { corner_radius } => (1, corner_radius),
            Shape::Round => (2, 0),
        };
        let mut f = [0; UPLINK - OVERHEAD];
        let mut n = 2;
        f[0] = OUT_DECLARE;
        let (percent, charging) = host.battery();
        let mut put = |bytes: &[u8]| {
            f[n..n + bytes.len()].copy_from_slice(bytes);
            n += bytes.len();
        };
        put(&[1]);
        for v in [p.width, p.height, p.density_ppi] {
            put(&v.to_le_bytes());
        }
        put(&[shape]);
        put(&corner.to_le_bytes());
        put(&[3, p.color_bits, 1, p.inputs]);
        put(&p.max_payload.to_le_bytes());
        put(&[p.haptics as u8, 0, 0, p.margin, p.top, p.bottom, percent, charging]);
        put(&APP_VERSION.to_le_bytes());
        put(&host.firmware());
        self.send(host, &mut f[..n])
    }

    pub fn message(&mut self, host: &mut dyn Host, bytes: &[u8]) -> bool {
        match (bytes.first(), self.link.trust) {
            (Some(&SEALED), Trust::Paired) => {
                let mut plain = [0; MAILBOX];
                let Some(plain) = self.link.open(bytes, &mut plain, &mut |state| host.save(state)) else {
                    return false;
                };
                self.accept(host, plain)
            }
            (_, Trust::Paired) => false,
            (Some(&IN_PAIR), _) => {
                if self.pad.open && self.pad.count > 0 {
                    return false;
                }
                let Some(pad) = Pad::start(bytes) else { return false };
                self.pad = pad;
                (self.pad_ms, self.tries) = (PAD_MS, 0);
                true
            }
            (_, Trust::Damaged) => false,
            _ => !self.pad.open && self.accept(host, bytes),
        }
    }

    fn accept(&mut self, host: &mut dyn Host, bytes: &[u8]) -> bool {
        match bytes {
            [IN_DECLARE] => {
                let up = self.declare(host);
                self.deck.set_link(up)
            }
            [IN_UNPAIR] if self.link.trust == Trust::Paired => {
                self.send(host, &mut [OUT_UNPAIRED, 0]);
                self.erase(host);
                true
            }
            _ => {
                let status = self.deck.receive(bytes);
                let up = self.send(host, &mut packet::ack_frame(0, bytes, status));
                let changed = self.deck.set_link(up);
                status.is_ok() || changed
            }
        }
    }

    fn erase(&mut self, host: &mut dyn Host) {
        host.erase();
        self.link = Link::new();
        self.trust_changed();
    }

    fn try_code(&mut self, host: &mut dyn Host) {
        let code: &[u8; CODE] = &self.pad.code;
        let known = self.link.key_seen;
        let paired = Link::pair(code, &self.pad.salt, &self.pad.proof).and_then(|mut link| {
            link.key_seen = known;
            link.reserve(&mut |state| host.save(state)).then_some(link)
        });
        if let Some(link) = paired {
            self.link = link;
            self.trust_changed();
            self.alive(host);
            self.declare(host);
            return;
        }
        host.buzz(255);
        self.tries += 1;
        (self.pad.count, self.pad.code) = (0, [0; CODE]);
        if self.tries == TRIES {
            self.pad = Pad::CLOSED;
        }
    }

    pub fn touch(&mut self, host: &mut dyn Host, state: u8, x: i32, y: i32) -> bool {
        if self.pad.open {
            if state != DOWN || !self.pad.press(x, y) {
                return false;
            }
            self.pad_ms = PAD_MS;
            if self.pad.count == CODE {
                self.try_code(host);
            }
            return true;
        }
        if state == DOWN && self.link.trust != Trust::Unpaired && !self.deck.live() {
            (self.hold, self.hold_ms) = (Some((x, y)), 0);
        }
        if state == UP || self.hold.is_some_and(|at| (at.0 - x).abs() > 16 || (at.1 - y).abs() > 16) {
            self.hold = None;
        }
        let r = self.deck.touch(state, x, y);
        if r.buzz != 0 {
            host.buzz(r.buzz);
        }
        let changed = r.event.is_some_and(|e| self.act(host, e));
        r.redraw || changed
    }

    fn act(&mut self, host: &mut dyn Host, e: Event) -> bool {
        let [lo, hi] = e.revision.to_le_bytes();
        let [surface, action, gesture, value] = e.bytes();
        let up = self.send(host, &mut [OUT_ACTION, 0, surface, action, gesture, value, lo, hi]);
        self.deck.set_link(up)
    }

    pub fn key(&mut self, host: &mut dyn Host, code: u32) -> bool {
        if code != KEY_SHORT_UP || self.key.take().is_some() || self.pad.open {
            return false;
        }
        if !self.link.key_seen {
            self.link.key_seen = true;
            self.deck.profile.inputs |= KEY;
            if self.link.trust == Trust::Paired {
                self.link.reserve(&mut |state| host.save(state));
            }
            self.declare(host);
        }
        let event = self.deck.key(1);
        self.alive(host);
        if !self.deck.linked() {
            return false;
        }
        (self.key, self.key_ms) = (Some(event), DOUBLE_MS);
        true
    }

    pub fn tick(&mut self, host: &mut dyn Host, ms: u32) -> bool {
        let mut redraw = self.deck.tick(ms);
        if self.key.is_some() {
            self.key_ms = self.key_ms.saturating_sub(ms);
            if self.key_ms == 0
                && let Some(event) = self.key.take()
            {
                redraw |= self.act(host, event);
            }
        }
        if self.pad.open {
            self.pad_ms = self.pad_ms.saturating_sub(ms);
            if self.pad_ms == 0 {
                self.pad = Pad::CLOSED;
                redraw = true;
            }
        }
        if self.hold.is_some() && !self.deck.live() {
            self.hold_ms = self.hold_ms.saturating_add(ms);
            if self.hold_ms >= ERASE_MS {
                self.erase(host);
                host.buzz(BUZZ);
                redraw = true;
            }
        }
        redraw
    }

    pub fn render(&self, s: &mut Surface) {
        if self.pad.open { self.pad.render(s) } else { self.deck.render(s) }
    }
}
