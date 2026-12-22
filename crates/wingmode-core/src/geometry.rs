use serde::{Deserialize, Serialize};

/// A point in physical pixels on the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// An axis-aligned rectangle in physical pixels. `w` and `h` are never negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// Builds a rectangle from left, top, right and bottom edges (right and bottom exclusive).
    pub fn from_ltrb(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self::new(left, top, (right - left).max(0), (bottom - top).max(0))
    }

    pub const fn right(&self) -> i32 {
        self.x + self.w
    }

    pub const fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub const fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub const fn area(&self) -> i64 {
        self.w as i64 * self.h as i64
    }

    pub const fn center(&self) -> Point {
        Point::new(self.x + self.w / 2, self.y + self.h / 2)
    }

    pub const fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.right() && p.y < self.bottom()
    }

    /// The overlap of two rectangles, or `None` when they do not overlap.
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let r = Rect::from_ltrb(
            self.x.max(other.x),
            self.y.max(other.y),
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        );
        (!r.is_empty()).then_some(r)
    }

    /// The parts of this rectangle that `other` does not cover, at most four.
    pub fn minus(&self, other: &Rect) -> Vec<Rect> {
        let Some(hole) = self.intersect(other) else {
            return if self.is_empty() { vec![] } else { vec![*self] };
        };
        [
            Rect::from_ltrb(self.x, self.y, self.right(), hole.y),
            Rect::from_ltrb(self.x, hole.bottom(), self.right(), self.bottom()),
            Rect::from_ltrb(self.x, hole.y, hole.x, hole.bottom()),
            Rect::from_ltrb(hole.right(), hole.y, self.right(), hole.bottom()),
        ]
        .into_iter()
        .filter(|r| !r.is_empty())
        .collect()
    }

    /// The smallest rectangle containing both. An empty rectangle contributes nothing.
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Rect::from_ltrb(
            self.x.min(other.x),
            self.y.min(other.y),
            self.right().max(other.right()),
            self.bottom().max(other.bottom()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn what_is_left_and_what_was_cut_make_the_whole(
            (x, y, w, h) in (-50i32..50, -50i32..50, 0i32..80, 0i32..80),
            (ox, oy, ow, oh) in (-50i32..50, -50i32..50, 0i32..80, 0i32..80),
        ) {
            let (a, b) = (Rect::new(x, y, w, h), Rect::new(ox, oy, ow, oh));
            let left = a.minus(&b);
            let cut = a.intersect(&b).map_or(0, |r| r.area());
            prop_assert_eq!(left.iter().map(Rect::area).sum::<i64>() + cut, a.area());
            for r in &left {
                prop_assert!(r.intersect(&b).is_none());
                prop_assert_eq!(r.intersect(&a), Some(*r));
            }
        }
    }

    #[test]
    fn intersect_overlapping() {
        let a = Rect::new(0, 0, 10, 10);
        let b = Rect::new(5, 5, 10, 10);
        assert_eq!(a.intersect(&b), Some(Rect::new(5, 5, 5, 5)));
    }

    #[test]
    fn intersect_touching_edges_is_none() {
        let a = Rect::new(0, 0, 10, 10);
        let b = Rect::new(10, 0, 10, 10);
        assert_eq!(a.intersect(&b), None);
    }

    #[test]
    fn union_negative_origin() {
        let a = Rect::new(-1920, 0, 1920, 1080);
        let b = Rect::new(0, 0, 2560, 1440);
        assert_eq!(a.union(&b), Rect::new(-1920, 0, 4480, 1440));
    }

    #[test]
    fn union_with_empty() {
        let a = Rect::new(3, 4, 5, 6);
        assert_eq!(a.union(&Rect::default()), a);
        assert_eq!(Rect::default().union(&a), a);
    }

    fn rect() -> impl Strategy<Value = Rect> {
        (-5000..5000i32, -5000..5000i32, 1..3000i32, 1..3000i32)
            .prop_map(|(x, y, w, h)| Rect::new(x, y, w, h))
    }

    proptest! {
        #[test]
        fn union_contains_both(a in rect(), b in rect()) {
            let u = a.union(&b);
            prop_assert_eq!(u.intersect(&a), Some(a));
            prop_assert_eq!(u.intersect(&b), Some(b));
        }

        #[test]
        fn intersection_is_inside_both(a in rect(), b in rect()) {
            if let Some(i) = a.intersect(&b) {
                prop_assert_eq!(a.intersect(&i), Some(i));
                prop_assert_eq!(b.intersect(&i), Some(i));
            }
        }
    }
}
