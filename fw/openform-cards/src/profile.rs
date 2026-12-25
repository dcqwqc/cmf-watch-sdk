use crate::raster::Area;

pub const APP_VERSION: u16 = 2;

#[derive(Copy, Clone, PartialEq)]
pub enum Shape {
    Absent,
    Rect { corner_radius: u16 },
    Round,
}

#[derive(Copy, Clone)]
pub struct Profile {
    pub width: u16,
    pub height: u16,
    pub density_ppi: u16,
    pub shape: Shape,
    pub color_bits: u8,
    pub inputs: u8,
    pub max_payload: u16,
    pub haptics: bool,
    pub margin: u8,
    pub top: u8,
    pub bottom: u8,
}

pub const WATCH: Profile = Profile {
    width: crate::WIDTH as u16,
    height: crate::HEIGHT as u16,
    density_ppi: 330,
    shape: Shape::Rect { corner_radius: 100 },
    color_bits: 16,
    inputs: crate::packet::TAP | crate::packet::DRAG,
    max_payload: (crate::MAILBOX - crate::seal::OVERHEAD) as u16,
    haptics: true,
    margin: 12,
    top: 56,
    bottom: 30,
};

impl Profile {
    pub fn holds(&self, a: Area, radius: i32) -> bool {
        let (w, h) = (self.width as i32, self.height as i32);
        let margin = self.margin as i32;
        let (top, bottom) = (margin.max(self.top as i32), h - margin.max(self.bottom as i32));
        if a.x0 < margin || a.x1 > w - margin || a.y0 < top || a.y1 > bottom {
            return false;
        }
        match self.shape {
            Shape::Absent => false,
            Shape::Rect { corner_radius } => {
                let corner = (corner_radius as i32).min(w.min(h) / 2);
                let allowed = corner - margin;
                let dx = (corner - (a.x0 + radius)).max(a.x1 - radius - (w - corner)).max(0);
                let dy = (corner - (a.y0 + radius)).max(a.y1 - radius - (h - corner)).max(0);
                let reach = allowed - radius;
                radius >= allowed || dx == 0 || dy == 0 || dx * dx + dy * dy <= reach * reach
            }
            Shape::Round => {
                [a.x0, a.x1].iter().all(|&x| [a.y0, a.y1].iter().all(|&y| self.within_circle(x, y, 0)))
            }
        }
    }

    pub fn holds_disc(&self, x: i32, y: i32, reach: i32) -> bool {
        match self.shape {
            Shape::Round => {
                y - reach >= self.top as i32
                    && y + reach <= self.height as i32 - self.bottom as i32
                    && self.within_circle(x, y, reach)
            }
            _ => self.holds(Area::new(x - reach, y - reach, x + reach, y + reach), reach),
        }
    }

    fn within_circle(&self, x: i32, y: i32, reach: i32) -> bool {
        let (w, h) = (self.width as i64, self.height as i64);
        let limit = w.min(h) - 2 * (self.margin as i64 + reach as i64);
        let (dx, dy) = (2 * x as i64 - w, 2 * y as i64 - h);
        limit >= 0 && dx * dx + dy * dy <= limit * limit
    }
}
