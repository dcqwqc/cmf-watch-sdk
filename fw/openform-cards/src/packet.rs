use crate::draw::{self, Align};
use crate::raster::Area;
use crate::tokens::{DISPLAY_RADIUS, SAFE_BOTTOM, SAFE_MARGIN, SAFE_TOP, XL};
use crate::{HEIGHT, WIDTH};

pub const MAX_PACKET: usize = 240;
pub const HEADER: usize = 12;
pub const MAX_BODY: usize = MAX_PACKET - HEADER;
pub const MAX_TTL: u16 = 3600;
pub const MAX_ZONES: usize = 8;
pub const MIN_TOUCH: i32 = 44;

pub const TEXT: u8 = 1;
pub const RECT: u8 = 2;
pub const LINE: u8 = 3;
pub const ARC: u8 = 4;
pub const TOUCH_ZONE: u8 = 5;
pub const HAPTIC: u8 = 6;

pub const TAP: u8 = 1;
pub const DRAG: u8 = 2;

#[repr(u8)]
#[derive(Copy, Clone, PartialEq, Debug)]
pub enum Reject {
    Short = 1,
    TooLong,
    Version,
    Kind,
    Flags,
    BodyLength,
    Ttl,
    Revision,
    BaseRevision,
    Opcode,
    Overrun,
    OpSize,
    Bounds,
    Value,
    Text,
    Zone,
    Haptic,
    Index,
    DeckFull,
}

impl Reject {
    pub fn name(code: u8) -> &'static str {
        const NAMES: [&str; 20] = [
            "ok", "short", "too-long", "version", "kind", "flags", "body-length", "ttl", "revision",
            "base-revision", "opcode", "overrun", "op-size", "bounds", "value", "text", "zone", "haptic", "index",
            "deck-full",
        ];
        NAMES.get(code as usize).copied().unwrap_or("unknown")
    }
}

#[derive(Copy, Clone, PartialEq, Debug)]
pub enum Kind {
    Full = 1,
    Delta,
    Clear,
    Expire,
}

#[derive(Copy, Clone)]
pub struct Header {
    pub kind: Kind,
    pub surface_id: u8,
    pub revision: u16,
    pub base: u16,
    pub ttl: u16,
}

#[derive(Copy, Clone)]
pub enum Op<'a> {
    Text { area: Area, color: u16, size: u8, align: Align, text: &'a str },
    Rect { area: Area, color: u16, radius: u8 },
    Line { from: (i32, i32), to: (i32, i32), color: u16, width: u8 },
    Arc { center: (i32, i32), radius: i32, start: i32, sweep: i32, color: u16, width: u8 },
    Zone { area: Area, action: u8, gestures: u8 },
    Haptic { action: u8, strength: u8 },
}

pub fn header(packet: &[u8]) -> Result<(Header, &[u8]), Reject> {
    if packet.len() < HEADER {
        return Err(Reject::Short);
    }
    if packet.len() > MAX_PACKET {
        return Err(Reject::TooLong);
    }
    let u = |i: usize| u16::from_le_bytes([packet[i], packet[i + 1]]);
    if packet[0] != 1 {
        return Err(Reject::Version);
    }
    let kind = match packet[1] {
        1 => Kind::Full,
        2 => Kind::Delta,
        3 => Kind::Clear,
        4 => Kind::Expire,
        _ => return Err(Reject::Kind),
    };
    if packet[3] != 0 {
        return Err(Reject::Flags);
    }
    let h = Header { kind, surface_id: packet[2], revision: u(4), base: u(6), ttl: u(8) };
    let body = &packet[HEADER..];
    if u(10) as usize != body.len() {
        return Err(Reject::BodyLength);
    }
    let drawing = matches!(kind, Kind::Full | Kind::Delta);
    if drawing == (h.ttl == 0) || h.ttl > MAX_TTL {
        return Err(Reject::Ttl);
    }
    if !drawing && !body.is_empty() {
        return Err(Reject::BodyLength);
    }
    if h.revision == 0 {
        return Err(Reject::Revision);
    }
    if (kind == Kind::Delta) == (h.base == 0) {
        return Err(Reject::BaseRevision);
    }
    Ok((h, body))
}

pub struct Ops<'a>(pub &'a [u8]);

impl<'a> Iterator for Ops<'a> {
    type Item = Result<(u8, &'a [u8]), Reject>;

    fn next(&mut self) -> Option<Self::Item> {
        let body = self.0;
        if body.is_empty() {
            return None;
        }
        self.0 = &[];
        let Some(&len) = body.get(1) else { return Some(Err(Reject::Overrun)) };
        let end = 2 + len as usize;
        if !(TEXT..=HAPTIC).contains(&body[0]) {
            return Some(Err(Reject::Opcode));
        }
        if end > body.len() {
            return Some(Err(Reject::Overrun));
        }
        self.0 = &body[end..];
        Some(Ok((body[0], &body[2..end])))
    }
}

pub fn ops(body: &[u8]) -> impl Iterator<Item = Op<'_>> {
    Ops(body).filter_map(|item| item.ok().and_then(|(code, p)| op(code, p).ok()))
}

fn inside_safe(a: Area, radius: i32) -> bool {
    if a.x0 < SAFE_MARGIN || a.x1 > WIDTH - SAFE_MARGIN || a.y0 < SAFE_TOP || a.y1 > SAFE_BOTTOM {
        return false;
    }
    let outer = DISPLAY_RADIUS - SAFE_MARGIN;
    let r = radius.min((a.x1 - a.x0) / 2).min((a.y1 - a.y0) / 2);
    let dx = (DISPLAY_RADIUS - (a.x0 + r)).max(a.x1 - r - (WIDTH - DISPLAY_RADIUS)).max(0);
    let dy = (DISPLAY_RADIUS - (a.y0 + r)).max(a.y1 - r - (HEIGHT - DISPLAY_RADIUS)).max(0);
    r >= outer || (dx == 0 || dy == 0) || (dx * dx + dy * dy <= (outer - r) * (outer - r))
}

pub fn op(code: u8, p: &[u8]) -> Result<Op<'_>, Reject> {
    let size = match code {
        TEXT => p.len().max(11),
        RECT | LINE => 11,
        ARC => 13,
        TOUCH_ZONE => 10,
        HAPTIC => 2,
        _ => return Err(Reject::Opcode),
    };
    if p.len() != size {
        return Err(Reject::OpSize);
    }
    let u = |i: usize| u16::from_le_bytes([p[i], p[i + 1]]) as i32;
    let area = || {
        let (x, y, w, h) = (u(0), u(2), u(4), u(6));
        if w == 0 || h == 0 || x + w > WIDTH || y + h > HEIGHT {
            return Err(Reject::Bounds);
        }
        Ok(Area::new(x, y, x + w, y + h))
    };
    let point = |i: usize| {
        let at = (u(i), u(i + 2));
        if at.0 >= WIDTH || at.1 >= HEIGHT { Err(Reject::Bounds) } else { Ok(at) }
    };
    Ok(match code {
        TEXT => {
            let area = area()?;
            let (size, align) = (p[10] & 0x0F, p[10] >> 4);
            if size > XL || align > 2 {
                return Err(Reject::Value);
            }
            if !inside_safe(area, 0) || area.y1 - area.y0 < draw::line_height(size) {
                return Err(Reject::Bounds);
            }
            let text = core::str::from_utf8(&p[11..]).map_err(|_| Reject::Text)?;
            if text.chars().any(|c| c.is_control() || (size == XL && !draw::has(size, c))) {
                return Err(Reject::Text);
            }
            let align = [Align::Left, Align::Center, Align::Right][align as usize];
            Op::Text { area, color: u(8) as u16, size, align, text }
        }
        RECT => {
            let area = area()?;
            let radius = p[10];
            let screen = area.x0 == 0 && area.y0 == 0 && area.x1 == WIDTH && area.y1 == HEIGHT && radius == 0;
            if !screen && !inside_safe(area, radius as i32) {
                return Err(Reject::Bounds);
            }
            Op::Rect { area, color: u(8) as u16, radius }
        }
        LINE => {
            let width = p[10];
            if !(2..=64).contains(&width) {
                return Err(Reject::Value);
            }
            let (from, to) = (point(0)?, point(4)?);
            let r = width as i32 / 2;
            for at in [from, to] {
                if !inside_safe(Area::new(at.0 - r, at.1 - r, at.0 + r, at.1 + r), r) {
                    return Err(Reject::Bounds);
                }
            }
            Op::Line { from, to, color: u(8) as u16, width }
        }
        ARC => {
            let (center, radius, start, sweep, width) = (point(0)?, u(4), u(6), u(8), p[12]);
            if start >= 360 || sweep > 360 || !(2..=64).contains(&width) || radius < width as i32 {
                return Err(Reject::Value);
            }
            let (x, y, r) = (center.0, center.1, radius);
            if r > WIDTH || !inside_safe(Area::new(x - r, y - r, x + r, y + r), r) {
                return Err(Reject::Bounds);
            }
            Op::Arc { center, radius, start, sweep, color: u(10) as u16, width }
        }
        TOUCH_ZONE => {
            let area = area()?;
            let (action, gestures) = (p[8], p[9]);
            if gestures == 0 || gestures > TAP | DRAG {
                return Err(Reject::Value);
            }
            if area.x1 - area.x0 < MIN_TOUCH || area.y1 - area.y0 < MIN_TOUCH {
                return Err(Reject::Zone);
            }
            if !inside_safe(area, 0) {
                return Err(Reject::Bounds);
            }
            Op::Zone { area, action, gestures }
        }
        _ => {
            if p[1] == 0 {
                return Err(Reject::Value);
            }
            Op::Haptic { action: p[0], strength: p[1] }
        }
    })
}

pub fn check(body: &[u8]) -> Result<(), Reject> {
    let mut zones = [(Area::new(0, 0, 0, 0), 0u8); MAX_ZONES];
    let mut n = 0;
    for item in Ops(body) {
        let (code, p) = item?;
        if let Op::Zone { area, action, .. } = op(code, p)? {
            if n == MAX_ZONES || zones[..n].iter().any(|z| z.1 == action || z.0.meets(area)) {
                return Err(Reject::Zone);
            }
            zones[n] = (area, action);
            n += 1;
        }
    }
    for item in ops(body) {
        if let Op::Haptic { action, .. } = item
            && !zones[..n].iter().any(|z| z.1 == action)
        {
            return Err(Reject::Haptic);
        }
    }
    Ok(())
}

pub fn patch(stored: &[u8], delta: &[u8], out: &mut [u8; MAX_BODY]) -> Result<usize, Reject> {
    let mut changes = Ops(delta);
    let mut next = changes.next().transpose()?;
    let mut n = 0;
    for (index, item) in Ops(stored).enumerate() {
        let (code, mut payload) = item?;
        if let Some((new_code, p)) = next {
            let (&at, rest) = p.split_first().ok_or(Reject::OpSize)?;
            if at as usize == index {
                if new_code != code {
                    return Err(Reject::Index);
                }
                payload = rest;
                next = changes.next().transpose()?;
            } else if (at as usize) < index {
                return Err(Reject::Index);
            }
        }
        let end = n + 2 + payload.len();
        if end > MAX_BODY {
            return Err(Reject::TooLong);
        }
        out[n] = code;
        out[n + 1] = payload.len() as u8;
        out[n + 2..end].copy_from_slice(payload);
        n = end;
    }
    if next.is_some() {
        return Err(Reject::Index);
    }
    check(&out[..n])?;
    Ok(n)
}

pub const OUT_ACTION: u8 = 0xC1;
pub const OUT_ACK: u8 = 0xC2;
pub const OUT_ALIVE: u8 = 0xC3;

pub fn action_frame(seq: u8, surface_id: u8, action_id: u8, gesture: u8, value: i8, revision: u16) -> [u8; 8] {
    let [lo, hi] = revision.to_le_bytes();
    [OUT_ACTION, seq, surface_id, action_id, gesture, value as u8, lo, hi]
}

pub fn ack_frame(seq: u8, packet: &[u8], status: Result<(), Reject>) -> [u8; 6] {
    let (id, lo, hi) = if packet.len() >= HEADER { (packet[2], packet[4], packet[5]) } else { (0, 0, 0) };
    [OUT_ACK, seq, id, lo, hi, status.err().map_or(0, |e| e as u8)]
}

pub fn alive_frame(seq: u8, surfaces: u8) -> [u8; 3] {
    [OUT_ALIVE, seq, surfaces]
}
