//! Accessibility-tree snapshots. See README.md for the design.

#[cfg(windows)]
pub mod win;

#[cfg(windows)]
pub use win::{UiaTree, find_window, list_windows};

use wingmode_core::Rect;

/// Most elements a snapshot lists.
pub const MAX_ELEMENTS: usize = 300;

/// Returns `true` when `el`'s center lies inside `container`.
/// When `container` is empty, returns `true` so callers do not drop elements blindly.
pub fn center_inside(el: Rect, container: Rect) -> bool {
    if container.w <= 0 || container.h <= 0 {
        return true;
    }
    let cx = el.x + el.w / 2;
    let cy = el.y + el.h / 2;
    cx >= container.x
        && cx <= container.x + container.w
        && cy >= container.y
        && cy <= container.y + container.h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn center_inside_filters_offscreen_elements() {
        let win = Rect::new(100, 100, 800, 600);
        assert!(center_inside(Rect::new(150, 150, 100, 30), win));
        assert!(!center_inside(Rect::new(920, 150, 100, 30), win));
        assert!(!center_inside(Rect::new(150, 720, 100, 30), win));
        // Empty container never filters out elements.
        assert!(center_inside(
            Rect::new(-500, -500, 10, 10),
            Rect::new(0, 0, 0, 0)
        ));
    }
}
