use crate::draw::{self, Align};
use crate::packet::{self, Kind, Op, Reject, DRAG, MAX_BODY, TAP};
use crate::raster::{Area, Surface};
use crate::tokens::{self, Skin, M, S, SKINS};
use crate::{HEIGHT, WIDTH};

pub const SLOTS: usize = 8;
const SLOP: i32 = 16;
const SWIPE: i32 = 60;
const STEP: i32 = 40;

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
    pub skin: u8,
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

impl Default for Deck {
    fn default() -> Deck {
        Deck::new()
    }
}

impl Deck {
    pub const fn new() -> Deck {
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
        Deck { cards: [EMPTY; SLOTS], shown: 0, link: false, press, skin: 0 }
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
        let (h, body) = packet::header(bytes)?;
        let found = self.find(h.surface_id);
        match h.kind {
            Kind::Full => {
                packet::check(body)?;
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
                let c = &mut self.cards[found.ok_or(Reject::BaseRevision)?];
                if c.ttl_ms == 0 || h.base != c.revision {
                    return Err(Reject::BaseRevision);
                }
                if h.revision <= c.revision {
                    return Err(Reject::Revision);
                }
                let mut next = [0; MAX_BODY];
                let n = packet::patch(&c.body[..c.len as usize], body, &mut next)?;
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
            gesture,
            value,
            revision: card.revision,
        });
        out
    }

    pub fn render(&self, s: &mut Surface) {
        let skin: &Skin = &SKINS[(self.skin as usize).min(SKINS.len() - 1)];
        let screen = Area::new(0, 0, WIDTH, HEIGHT);
        s.fill(screen, skin.bg);
        let notice = |s: &mut Surface, message: &str| {
            let area = Area::new(24, 224, WIDTH - 24, 224 + draw::line_height(M));
            draw::text(s, area, skin.text, M, Align::Center, message);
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
            Some(_) => notice(s, tokens::TEXT_EXPIRED),
            None => notice(s, if self.link { tokens::TEXT_EMPTY } else { tokens::TEXT_NO_CONNECTION }),
        }
        if !self.link && self.shown_card().is_some() {
            draw::dim(s, screen, 0);
            let pill = Area::new(130, 8, WIDTH - 130, 50);
            draw::rect(s, pill, skin.warn, 255);
            let label = Area::new(130, 10, WIDTH - 130, 10 + draw::line_height(S));
            draw::text(s, label, skin.on_warn, S, Align::Center, tokens::TEXT_OFFLINE);
        }
        let count = self.cards.iter().filter(|c| c.used).count() as i32;
        if count > 1 {
            let mut x = WIDTH / 2 - (count - 1) * 10;
            let mut ids = self.cards.iter().filter(|c| c.used).map(|c| c.id as i32).min();
            while let Some(id) = ids {
                s.disc((x, 487), if id == self.shown as i32 { 7 } else { 3 }, skin.dot);
                x += 20;
                ids = self.cards.iter().filter(|c| c.used && c.id as i32 > id).map(|c| c.id as i32).min();
            }
        }
    }
}
