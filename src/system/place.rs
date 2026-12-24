//! Where the figure stands.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// The place she was left at. At an edge it is the edge that is remembered, wherever that moves to.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    #[serde(default)]
    pub wall: String,
    #[serde(default)]
    pub floor: bool,
}

/// Bounds for a figure of this shape, whole and inside the area; the bottom right corner if she never moved.
pub fn place(spot: Option<&Spot>, aspect: f64, area: Area, wanted: f64) -> Area {
    let height = wanted.min(area.height as f64).min(area.width as f64 / aspect).round().max(1.0);
    let width = (height * aspect).round().max(1.0) as i32;
    let height = height as i32;
    let right = (area.x + area.width - width).max(area.x);
    let bottom = (area.y + area.height - height).max(area.y);
    let (x, y) = match spot {
        None => (right, bottom),
        Some(s) => (
            match s.wall.as_str() {
                "right" => right,
                "left" => area.x,
                _ => s.x.clamp(area.x, right),
            },
            if s.floor { bottom } else { s.y.clamp(area.y, bottom) },
        ),
    };
    Area { x, y, width, height }
}

pub fn settle(at: Area, area: Area) -> Spot {
    let wall = if at.x == area.x + area.width - at.width { "right" } else if at.x == area.x { "left" } else { "" };
    Spot { x: at.x, y: at.y, wall: wall.into(), floor: at.y == area.y + area.height - at.height }
}

/// Where a panel of this size goes: beside her where there is more room, its foot on a level with hers.
pub fn beside(her: Area, (width, height): (i32, i32), area: Area) -> Area {
    let (width, height) = (width.min(area.width), height.min(area.height));
    let x = if left_side(her, area) { her.x - width - 8 } else { her.x + her.width + 8 };
    let x = x.clamp(area.x, area.x + area.width - width);
    let y = (her.y + her.height - height).clamp(area.y, area.y + area.height - height);
    Area { x, y, width, height }
}

/// Whether there is more room to the left of her than to the right.
pub fn left_side(at: Area, area: Area) -> bool {
    at.x - area.x >= area.x + area.width - at.x - at.width
}

/// The area a point is in, or the one nearest to it.
pub fn nearest(areas: &[Area], x: i32, y: i32) -> Area {
    let far = |a: &Area| {
        let dx = (a.x - x).max(x - (a.x + a.width - 1)).max(0) as i64;
        let dy = (a.y - y).max(y - (a.y + a.height - 1)).max(0) as i64;
        dx * dx + dy * dy
    };
    areas.iter().copied().min_by_key(far).unwrap_or(Area { x: 0, y: 0, width: 1920, height: 1080 })
}

pub fn overlap(a: Area, b: Area) -> Option<Area> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (width, height) = ((a.x + a.width).min(b.x + b.width) - x, (a.y + a.height).min(b.y + b.height) - y);
    (width > 0 && height > 0).then_some(Area { x, y, width, height })
}
