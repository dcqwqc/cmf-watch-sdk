use crate::draw::Align;
use crate::raster::Area;
use crate::profile::Profile;

pub const MAX_PACKET: usize = 250;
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
pub const LONG_PRESS: u8 = 4;
pub const KEY: u8 = 8;
pub const CROWN: u8 = 16;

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
    if !drawing && !body.is_empty() {
        return Err(Reject::BodyLength);
    }
    if drawing == (h.ttl == 0) || h.ttl > MAX_TTL {
        return Err(Reject::Ttl);
    }
    if h.revision == 0 || (kind == Kind::Delta && h.base != 0 && h.revision <= h.base) {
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
        if w == 0 || h == 0 {
            return Err(Reject::Value);
        }
        Ok(Area::new(x, y, x + w, y + h))
    };
    Ok(match code {
        TEXT => {
            let area = area()?;
            let (size, align) = (p[10] & 0x0F, p[10] >> 4);
            if size > 3 || align > 2 {
                return Err(Reject::Value);
            }
            let text = core::str::from_utf8(&p[11..]).map_err(|_| Reject::Text)?;
            if text.chars().any(char::is_control) {
                return Err(Reject::Text);
            }
            let align = [Align::Left, Align::Center, Align::Right][align as usize];
            Op::Text { area, color: u(8) as u16, size, align, text }
        }
        RECT => {
            Op::Rect { area: area()?, color: u(8) as u16, radius: p[10] }
        }
        LINE => {
            let width = p[10];
            if !(2..=64).contains(&width) {
                return Err(Reject::Value);
            }
            Op::Line { from: (u(0), u(2)), to: (u(4), u(6)), color: u(8) as u16, width }
        }
        ARC => {
            let (center, radius, start, sweep, width) = ((u(0), u(2)), u(4), u(6), u(8), p[12]);
            if start >= 360 || sweep > 360 || !(2..=64).contains(&width) || radius < width as i32 {
                return Err(Reject::Value);
            }
            Op::Arc { center, radius, start, sweep, color: u(10) as u16, width }
        }
        TOUCH_ZONE => {
            let area = area()?;
            let (action, gestures) = (p[8], p[9]);
            if gestures == 0 || gestures > TAP | DRAG | LONG_PRESS | KEY | CROWN {
                return Err(Reject::Value);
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

fn inside(profile: &Profile, item: &Op) -> bool {
    match *item {
        Op::Text { area, .. } | Op::Zone { area, .. } => profile.holds(area, 0),
        Op::Rect { area: a, radius, .. } => {
            profile.holds(a, (radius as i32).min((a.x1 - a.x0) / 2).min((a.y1 - a.y0) / 2))
        }
        Op::Line { from, to, width, .. } => {
            let reach = width as i32 / 2;
            profile.holds_disc(from.0, from.1, reach) && profile.holds_disc(to.0, to.1, reach)
        }
        Op::Arc { center, radius, .. } => profile.holds_disc(center.0, center.1, radius),
        Op::Haptic { .. } => true,
    }
}

pub fn check_surface(profile: &Profile, body: &[u8]) -> Result<(), Reject> {
    if !ops(body).all(|item| inside(profile, &item)) {
        return Err(Reject::Bounds);
    }
    let mut zones = [(Area::new(0, 0, 0, 0), 0u8); MAX_ZONES];
    let mut n = 0;
    for item in ops(body) {
        if let Op::Zone { area, action, gestures } = item {
            let small = area.x1 - area.x0 < MIN_TOUCH || area.y1 - area.y0 < MIN_TOUCH;
            let clash = zones[..n].iter().any(|z| z.1 == action || z.0.meets(area));
            if small || clash || gestures & !profile.inputs != 0 || n == MAX_ZONES {
                return Err(Reject::Zone);
            }
            zones[n] = (area, action);
            n += 1;
        }
    }
    for item in ops(body) {
        if let Op::Haptic { action, .. } = item
            && (!profile.haptics || !zones[..n].iter().any(|z| z.1 == action))
        {
            return Err(Reject::Haptic);
        }
    }
    Ok(())
}

pub fn check_ops(body: &[u8]) -> Result<(), Reject> {
    Ops(body).try_for_each(|item| item.and_then(|(code, p)| op(code, p)).map(|_| ()))
}

pub fn check_changes(body: &[u8]) -> Result<(), Reject> {
    let mut last = None;
    for item in Ops(body) {
        let (code, p) = item?;
        let (&index, rest) = p.split_first().ok_or(Reject::OpSize)?;
        op(code, rest)?;
        if last.is_some_and(|last| last >= index) {
            return Err(Reject::Index);
        }
        last = Some(index);
    }
    Ok(())
}

pub fn patch(profile: &Profile, stored: &[u8], delta: &[u8], out: &mut [u8; MAX_BODY]) -> Result<usize, Reject> {
    let change = |index: usize| {
        Ops(delta).flatten().find(|(_, p)| p.first().is_some_and(|&at| at as usize == index))
    };
    let count = Ops(stored).count();
    for (code, p) in Ops(delta).flatten() {
        let index = *p.first().ok_or(Reject::OpSize)? as usize;
        if index >= count || Ops(stored).flatten().nth(index).is_none_or(|(old, _)| old != code) {
            return Err(Reject::Index);
        }
    }
    let mut n = 0;
    for (index, (code, old)) in Ops(stored).flatten().enumerate() {
        let payload = change(index).map_or(old, |(_, p)| &p[1..]);
        let end = n + 2 + payload.len();
        if end > MAX_BODY || HEADER + end > profile.max_payload as usize {
            return Err(Reject::TooLong);
        }
        out[n] = code;
        out[n + 1] = payload.len() as u8;
        out[n + 2..end].copy_from_slice(payload);
        n = end;
    }
    check_surface(profile, &out[..n])?;
    Ok(n)
}

pub const OUT_ACTION: u8 = 0xC1;
pub const OUT_ACK: u8 = 0xC2;
pub const OUT_ALIVE: u8 = 0xC3;
pub const OUT_DECLARE: u8 = 0xC4;
pub const OUT_UNPAIRED: u8 = 0xC5;
pub const OUT_MEASURED: u8 = 0xC6;

pub fn ack_frame(seq: u8, packet: &[u8], status: Result<(), Reject>) -> [u8; 6] {
    let (id, lo, hi) = if packet.len() >= HEADER { (packet[2], packet[4], packet[5]) } else { (0, 0, 0) };
    [OUT_ACK, seq, id, lo, hi, status.err().map_or(0, |e| e as u8)]
}
