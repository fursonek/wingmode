//! Physical pixels ↔ the normalised 0..=65535 units `SendInput` uses for absolute moves over
//! the whole virtual desktop.

use wingmode_core::{Point, Rect};

/// Physical pixel → normalised units. `desk` is the virtual desktop (it can start at a
/// negative origin when a monitor sits left of or above the primary).
pub fn to_normalized(desk: Rect, p: Point) -> (i32, i32) {
    let span = |len: i32| (len - 1).max(1) as f64;
    let nx = ((p.x - desk.x) as f64 * 65535.0 / span(desk.w)).round() as i32;
    let ny = ((p.y - desk.y) as f64 * 65535.0 / span(desk.h)).round() as i32;
    (nx.clamp(0, 65535), ny.clamp(0, 65535))
}

/// Normalised units → physical pixel; the inverse of [`to_normalized`].
pub fn from_normalized(desk: Rect, nx: i32, ny: i32) -> Point {
    let span = |len: i32| (len - 1).max(1) as f64;
    Point::new(
        desk.x + (nx as f64 * span(desk.w) / 65535.0).round() as i32,
        desk.y + (ny as f64 * span(desk.h) / 65535.0).round() as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn corners_map_to_extremes() {
        let desk = Rect::new(-1920, -200, 1920 + 2560, 1440 + 200);
        assert_eq!(to_normalized(desk, Point::new(-1920, -200)), (0, 0));
        assert_eq!(to_normalized(desk, Point::new(2559, 1439)), (65535, 65535));
    }

    fn layout() -> impl Strategy<Value = Rect> {
        prop_oneof![
            Just(Rect::new(0, 0, 1920, 1080)),
            Just(Rect::new(0, 0, 3840, 2160)),
            Just(Rect::new(-1920, 0, 1920 + 2560, 1440)),
            Just(Rect::new(-2560, -360, 2560 + 1920 + 1080, 1920 + 360)),
            (-8000..0i32, -4000..0i32, 640..16000i32, 480..8000i32)
                .prop_map(|(x, y, w, h)| Rect::new(x, y, w, h)),
        ]
    }

    proptest! {
        #[test]
        fn round_trip_within_one_pixel(desk in layout(), fx in 0.0..1.0f64, fy in 0.0..1.0f64) {
            let p = Point::new(
                desk.x + (fx * (desk.w - 1) as f64) as i32,
                desk.y + (fy * (desk.h - 1) as f64) as i32,
            );
            let (nx, ny) = to_normalized(desk, p);
            let back = from_normalized(desk, nx, ny);
            prop_assert!((back.x - p.x).abs() <= 1 && (back.y - p.y).abs() <= 1,
                "{:?} -> ({}, {}) -> {:?} on {:?}", p, nx, ny, back, desk);
        }
    }
}
