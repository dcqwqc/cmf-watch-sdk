use crate::deck::{Deck, Event, DOWN, UP};
use crate::packet::{self, KEY, OUT_ACTION, OUT_ALIVE, OUT_DECLARE, OUT_MEASURED, OUT_UNPAIRED};
use crate::pair::{Pairing, Stage, TEXT};
use crate::random::REPORT;
use crate::profile::{Shape, APP_VERSION, WATCH};
use crate::raster::Surface;
use crate::seal::{Link, Trust, OVERHEAD, SALT, SEALED, TAG};
use crate::MAILBOX;
use core::mem::MaybeUninit;

pub const IN_DECLARE: u8 = 0xE0;
pub const IN_PAIR: u8 = 0xE1;
pub const IN_UNPAIR: u8 = 0xE2;
pub const IN_CONFIRM: u8 = 0xE3;
pub const IN_MEASURE: u8 = 0xE4;
pub const KEY_SHORT_UP: u32 = 0x0400_0001;
const DOUBLE_MS: u32 = 450;
const ERASE_MS: u32 = 5000;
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
    fn clock(&mut self) -> u32;
}

pub struct Port {
    pub deck: Deck,
    link: Link,
    pairing: Pairing,
    seq: u8,
    key: Option<Event>,
    key_ms: u32,
    hold: Option<(i32, i32)>,
    hold_ms: u32,
}

impl Port {
    const BLANK: Port = Port {
        deck: Deck::new(WATCH),
        link: Link::new(),
        pairing: Pairing::CLOSED,
        seq: 0,
        key: None,
        key_ms: 0,
        hold: None,
        hold_ms: 0,
    };

    pub fn new(state: &[u8]) -> Port {
        let mut port = Port::BLANK;
        port.restore(state);
        port
    }

    #[inline(never)]
    pub fn new_in(place: &mut MaybeUninit<Port>, state: &[u8]) {
        static BLANK: Port = Port::BLANK;
        unsafe {
            core::ptr::copy_nonoverlapping(&BLANK, place.as_mut_ptr(), 1);
            place.assume_init_mut().restore(state);
        }
    }

    fn restore(&mut self, state: &[u8]) {
        self.link = Link::load(state);
        self.trust_changed();
    }

    fn trust_changed(&mut self) {
        self.deck.wipe();
        self.deck.welcome = self.link.trust != Trust::Paired;
        self.deck.profile.inputs = WATCH.inputs | if self.link.key_seen { KEY } else { 0 };
        self.pairing = Pairing::CLOSED;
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

    #[inline(never)]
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
            (Some(&IN_PAIR), _) => bytes.len() == 1 && self.begin(Stage::Collect),
            (Some(&IN_CONFIRM), _) => self.confirm(host, bytes),
            (_, Trust::Damaged) => false,
            _ => !self.pairing() && self.accept(host, bytes),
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
            [IN_MEASURE] => self.begin(Stage::Measure),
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

    pub fn pairing(&self) -> bool {
        self.pairing.stage != Stage::Closed
    }

    pub fn code(&self) -> Option<[u8; TEXT]> {
        self.pairing.text()
    }

    fn begin(&mut self, stage: Stage) -> bool {
        if self.pairing() {
            return false;
        }
        self.pairing = Pairing::open(stage);
        true
    }

    fn confirm(&mut self, host: &mut dyn Host, bytes: &[u8]) -> bool {
        let Some(secret) = self.pairing.secret() else { return false };
        if bytes.len() != 1 + SALT + TAG {
            return false;
        }
        let link = Link::pair(secret, &bytes[1..=SALT], &bytes[1 + SALT..]);
        self.adopt(host, link)
    }

    fn adopt(&mut self, host: &mut dyn Host, link: Option<Link>) -> bool {
        let known = self.link.key_seen;
        let link = link.and_then(|mut link| {
            link.key_seen = known;
            link.reserve(&mut |state| host.save(state)).then_some(link)
        });
        if let Some(link) = link {
            self.link = link;
            self.trust_changed();
            self.alive(host);
            self.declare(host);
            return true;
        }
        host.buzz(255);
        self.pairing.tries += 1;
        if self.pairing.tries < TRIES {
            return false;
        }
        self.pairing = Pairing::CLOSED;
        true
    }

    #[inline(never)]
    fn measured(&mut self, host: &mut dyn Host) -> bool {
        if !self.pairing.measured() {
            return false;
        }
        let mut frame = [0; 2 + REPORT];
        frame[0] = OUT_MEASURED;
        frame[2..].copy_from_slice(&self.pairing.pool.report());
        self.send(host, &mut frame);
        self.pairing = Pairing::CLOSED;
        true
    }

    pub fn touch(&mut self, host: &mut dyn Host, state: u8, x: i32, y: i32) -> bool {
        if self.pairing() {
            let redraw = self.pairing.touch(state != UP, state == DOWN, x, y, host.clock());
            return self.measured(host) || redraw;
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
        if code != KEY_SHORT_UP || self.key.take().is_some() || self.pairing() {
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
        if self.pairing() {
            redraw |= self.pairing.tick(ms);
            redraw |= self.measured(host);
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
        if self.pairing() { self.pairing.render(s) } else { self.deck.render(s) }
    }
}
