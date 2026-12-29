use crate::draw::{self, Align};
use crate::packet::{self, Kind, Op, Reject, CROWN, DRAG, KEY, LONG_PRESS, MAX_BODY, TAP};
use crate::raster::{Area, Surface};
use crate::profile::Profile;
use crate::tokens;
use crate::{HEIGHT, WIDTH};

pub const SLOTS: usize = 8;
const SLOP: i32 = 16;
const SWIPE: i32 = 60;
const STEP: i32 = 40;
const SMALL: u8 = 1;
const BODY: u8 = 2;
const TEXT_EXPIRED: &str = "Expired";
const TEXT_OFFLINE: &str = "Offline";
pub const TEXT_UNPAIRED: &str = "Connect this watch in OpenForm";

pub const UP: u8 = 0;
pub const DOWN: u8 = 1;
pub const MOVE: u8 = 2;

#[derive(Copy, Clone)]
struct Card {
    used: bool,
    id: u8,
    revision: u16,
    ttl_ms: u32,
    len: u8,
    body: [u8; MAX_BODY],
}

const EMPTY: Card = Card { used: false, id: 0, revision: 0, ttl_ms: 0, len: 0, body: [0; MAX_BODY] };

#[derive(Copy, Clone, Default)]
struct Press {
    active: bool,
    moved: bool,
    x: i32,
    y: i32,
    zone: bool,
    area: (i32, i32, i32, i32),
    action: u8,
    gestures: u8,
}

pub struct Deck {
    cards: [Card; SLOTS],
    shown: u8,
    link: bool,
    press: Press,
    pub profile: Profile,
    pub welcome: bool,
}

#[derive(Copy, Clone)]
pub struct Event {
    pub surface_id: u8,
    pub action_id: u8,
    pub gesture: u8,
    pub value: i8,
    pub revision: u16,
}

#[derive(Copy, Clone, Default)]
pub struct Reaction {
    pub redraw: bool,
    pub buzz: u8,
    pub event: Option<Event>,
}

fn code(bit: u8) -> u8 {
    bit.trailing_zeros() as u8 + 1
}

impl Event {
    pub fn bytes(&self) -> [u8; 4] {
        [self.surface_id, self.action_id, self.gesture, self.value as u8]
    }
}

impl Deck {
    pub const fn new(profile: Profile) -> Deck {
        let press = Press {
            active: false,
            moved: false,
            x: 0,
            y: 0,
            zone: false,
            area: (0, 0, 0, 0),
            action: 0,
            gestures: 0,
        };
        Deck { cards: [EMPTY; SLOTS], shown: 0, link: false, press, profile, welcome: true }
    }

    fn find(&self, id: u8) -> Option<usize> {
        self.cards.iter().position(|c| c.used && c.id == id)
    }

    pub fn count(&self) -> u8 {
        self.cards.iter().filter(|c| c.used && c.ttl_ms > 0).count() as u8
    }

    fn neighbour(&self, forward: bool) -> Option<u8> {
        let ids = self.cards.iter().filter(|c| c.used).map(|c| c.id);
        if forward {
            ids.filter(|&id| id > self.shown).min()
        } else {
            ids.filter(|&id| id < self.shown).max()
        }
    }

    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), Reject> {
        if bytes.len() >= packet::HEADER && bytes.len() > self.profile.max_payload as usize {
            return Err(Reject::TooLong);
        }
        let (h, body) = packet::header(bytes)?;
        let found = self.find(h.surface_id);
        match h.kind {
            Kind::Full => {
                packet::check_ops(body)?;
                packet::check_surface(&self.profile, body)?;
                let at = found
                    .or_else(|| self.cards.iter().position(|c| !c.used))
                    .or_else(|| self.cards.iter().position(|c| c.ttl_ms == 0 && c.id != self.shown))
                    .ok_or(Reject::DeckFull)?;
                if self.find(self.shown).is_none() {
                    self.shown = h.surface_id;
                }
                let c = &mut self.cards[at];
                c.used = true;
                c.id = h.surface_id;
                c.revision = h.revision;
                c.ttl_ms = h.ttl as u32 * 1000;
                c.len = body.len() as u8;
                c.body = [0; MAX_BODY];
                c.body[..body.len()].copy_from_slice(body);
            }
            Kind::Delta => {
                packet::check_changes(body)?;
                let c = &mut self.cards[found.ok_or(Reject::BaseRevision)?];
                if c.ttl_ms == 0 || h.base != c.revision {
                    return Err(Reject::BaseRevision);
                }
                let mut next = [0; MAX_BODY];
                let n = packet::patch(&self.profile, &c.body[..c.len as usize], body, &mut next)?;
                c.revision = h.revision;
                c.ttl_ms = h.ttl as u32 * 1000;
                c.len = n as u8;
                c.body = next;
            }
            Kind::Clear => {
                let Some(at) = found else { return Ok(()) };
                self.cards[at] = EMPTY;
                if self.shown == h.surface_id {
                    self.press.active = false;
                    self.shown = self.neighbour(true).or_else(|| self.neighbour(false)).unwrap_or(0);
                }
            }
            Kind::Expire => {
                let Some(at) = found else { return Ok(()) };
                self.cards[at] = Card { used: true, id: h.surface_id, revision: h.revision, ..EMPTY };
            }
        }
        if h.surface_id == self.shown {
            self.press.active = false;
        }
        Ok(())
    }

    pub fn tick(&mut self, ms: u32) -> bool {
        let mut redraw = false;
        for c in &mut self.cards {
            if c.used && c.ttl_ms > 0 {
                c.ttl_ms = c.ttl_ms.saturating_sub(ms);
                if c.ttl_ms == 0 {
                    *c = Card { used: true, id: c.id, revision: c.revision, ..EMPTY };
                    if c.id == self.shown {
                        self.press.active = false;
                        redraw = true;
                    }
                }
            }
        }
        redraw
    }

    pub fn set_link(&mut self, up: bool) -> bool {
        let changed = self.link != up;
        self.link = up;
        if changed {
            self.press.active = false;
        }
        changed
    }

    fn shown_card(&self) -> Option<&Card> {
        self.find(self.shown).map(|i| &self.cards[i])
    }

    fn live_body(&self) -> Option<&[u8]> {
        self.shown_card().filter(|c| c.ttl_ms > 0).map(|c| &c.body[..c.len as usize])
    }

    pub fn linked(&self) -> bool {
        self.link
    }

    pub fn live(&self) -> bool {
        self.live_body().is_some()
    }

    pub fn wipe(&mut self) {
        for card in &mut self.cards {
            *card = EMPTY;
        }
        self.shown = 0;
        self.press.active = false;
    }

    pub fn key(&self, value: i8) -> Event {
        let card = self.shown_card().filter(|c| c.ttl_ms > 0);
        let action = self.live_body().and_then(|body| {
            packet::ops(body).find_map(|op| match op {
                Op::Zone { action, gestures, .. } if gestures & KEY != 0 => Some(action),
                _ => None,
            })
        });
        Event {
            surface_id: card.map_or(0, |c| c.id),
            action_id: action.unwrap_or(0),
            gesture: code(KEY),
            value,
            revision: card.map_or(0, |c| c.revision),
        }
    }

    pub fn check_event(&self, frame: &[u8], revision: u16) -> Result<(), &'static str> {
        let &[surface_id, action_id, gesture, value] = frame else { return Err("length") };
        if !(code(TAP)..=code(CROWN)).contains(&gesture) {
            return Err("gesture");
        }
        let bit = 1 << (gesture - 1);
        if bit & (TAP | LONG_PRESS) != 0 && value != 0 {
            return Err("value");
        }
        let card = self.find(surface_id).map(|i| &self.cards[i]).filter(|c| c.ttl_ms > 0).ok_or("surface")?;
        if card.revision != revision {
            return Err("revision");
        }
        let gestures = packet::ops(&card.body[..card.len as usize]).find_map(|op| match op {
            Op::Zone { action, gestures, .. } if action == action_id => Some(gestures),
            _ => None,
        });
        if gestures.ok_or("action")? & bit == 0 { Err("gesture") } else { Ok(()) }
    }

    pub fn touch(&mut self, state: u8, x: i32, y: i32) -> Reaction {
        let mut out = Reaction::default();
        if state == DOWN {
            let mut press = Press { active: true, x, y, ..Press::default() };
            if let Some(body) = self.live_body().filter(|_| self.link) {
                for op in packet::ops(body) {
                    if let Op::Zone { area, action, gestures } = op
                        && (area.x0..area.x1).contains(&x)
                        && (area.y0..area.y1).contains(&y)
                    {
                        press.zone = true;
                        press.area = (area.x0, area.y0, area.x1, area.y1);
                        press.action = action;
                        press.gestures = gestures;
                    }
                }
                for op in packet::ops(body) {
                    if let Op::Haptic { action, strength } = op
                        && press.zone
                        && action == press.action
                    {
                        out.buzz = strength;
                    }
                }
            }
            out.redraw = press.zone;
            self.press = press;
            return out;
        }
        if !self.press.active {
            return out;
        }
        let p = self.press;
        let (dx, dy) = (x.saturating_sub(p.x), y.saturating_sub(p.y));
        let moved = p.moved || dx.saturating_abs() > SLOP || dy.saturating_abs() > SLOP;
        if state == MOVE {
            out.redraw = moved != p.moved && p.zone && p.gestures & DRAG == 0;
            self.press.moved = moved;
            return out;
        }
        self.press.active = false;
        out.redraw = p.zone;
        let (ax, ay) = (dx.saturating_abs(), dy.saturating_abs());
        if ax >= SWIPE && ax > ay {
            if let Some(id) = self.neighbour(dx < 0) {
                self.shown = id;
                out.redraw = true;
            }
            return out;
        }
        let Some(card) = self.shown_card().filter(|c| c.ttl_ms > 0) else { return out };
        if !p.zone || !self.link {
            return out;
        }
        let gesture = if p.gestures & DRAG != 0 && ay >= STEP && ay > ax {
            Some((DRAG, (dy.saturating_neg() / STEP).clamp(-127, 127) as i8))
        } else if p.gestures & TAP != 0 && !moved {
            Some((TAP, 0))
        } else {
            None
        };
        out.event = gesture.map(|(gesture, value)| Event {
            surface_id: card.id,
            action_id: p.action,
            gesture: code(gesture),
            value,
            revision: card.revision,
        });
        out
    }

    pub fn render(&self, s: &mut Surface) {
        let screen = Area::new(0, 0, WIDTH, HEIGHT);
        s.fill(screen, tokens::CANVAS);
        let notice = |s: &mut Surface, message: &str| {
            let area = Area::new(24, 236, WIDTH - 24, 236 + draw::line_height(BODY));
            draw::text(s, area, tokens::INK, BODY, Align::Center, message);
        };
        match self.shown_card() {
            Some(c) if c.ttl_ms > 0 => {
                for op in packet::ops(&c.body[..c.len as usize]) {
                    draw::op(s, op);
                }
                let p = self.press;
                if p.active && p.zone && (!p.moved || p.gestures & DRAG != 0) {
                    let area = Area::new(p.area.0, p.area.1, p.area.2, p.area.3);
                    let shape = packet::ops(&c.body[..c.len as usize]).find_map(|op| match op {
                        Op::Rect { area: a, radius, .. } if (a.x0, a.y0, a.x1, a.y1) == p.area => Some(radius as i32),
                        _ => None,
                    });
                    draw::dim(s, area, shape.unwrap_or(WIDTH));
                }
            }
            Some(_) => notice(s, TEXT_EXPIRED),
            None if self.welcome => notice(s, TEXT_UNPAIRED),
            None => {}
        }
        if !self.link && (self.shown_card().is_some() || !self.welcome) {
            draw::dim(s, screen, 0);
            let pill = Area::new(150, 12, WIDTH - 150, 48);
            draw::rect(s, pill, tokens::MARK, 255);
            let label = Area::new(150, 18, WIDTH - 150, 18 + draw::line_height(SMALL));
            draw::text(s, label, tokens::ON_MARK, SMALL, Align::Center, TEXT_OFFLINE);
        }
        let count = self.cards.iter().filter(|c| c.used).count() as i32;
        if count > 1 {
            let mut x = WIDTH / 2 - (count - 1) * 10;
            let mut ids = self.cards.iter().filter(|c| c.used).map(|c| c.id as i32).min();
            while let Some(id) = ids {
                s.disc((x, 487), if id == self.shown as i32 { 7 } else { 3 }, tokens::DOT);
                x += 20;
                ids = self.cards.iter().filter(|c| c.used && c.id as i32 > id).map(|c| c.id as i32).min();
            }
        }
    }
}
