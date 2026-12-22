//! The windows around the one in front: which are private, which one a click really lands in.

use wingmode_core::{Action, Foreground, Injector, Point, Target, UiTree, WindowInfo, app_name};
use wingmode_safety::lists::{BROWSERS, OWN_APPS};

use super::Operator;
use super::cockpit::Cockpit;
use super::seen::{Landing, Place};

impl<T: UiTree, I: Injector, O: Operator> Cockpit<'_, T, I, O> {
    /// The open windows, front first, with the private ones marked: by the app, by the title,
    /// and a browser's by the page in it.
    pub fn windows(&mut self) -> Vec<WindowInfo> {
        let mut all = self.tree.windows();
        // The window in front may go to another page while it is there.
        self.pages.retain(|(at, title, _)| {
            let there = |w: &WindowInfo| w.handle == *at && w.title == *title && !w.front;
            all.iter().any(there)
        });
        for w in &mut all {
            w.private = self.opts.policy.hides(&w.app, &w.title)
                || self
                    .page_behind(w)
                    .is_some_and(|url| self.opts.policy.hides_page(&url));
        }
        all
    }

    /// The address of the page in `w`, when `w` is a browser's window behind the front one and
    /// it can be read.
    fn page_behind(&mut self, w: &WindowInfo) -> Option<String> {
        if !shows_a_page(w) {
            return None;
        }
        let known =
            |(at, title, _): &&(isize, String, String)| *at == w.handle && *title == w.title;
        if let Some((_, _, url)) = self.pages.iter().find(known) {
            return Some(url.clone());
        }
        let url = self.tree.page_in(w)?;
        self.pages.push((w.handle, w.title.clone(), url.clone()));
        Some(url)
    }

    /// Whether `w` may show a page the person listed, and nobody can tell.
    pub fn page_unknown(&mut self, w: &WindowInfo) -> bool {
        self.opts.policy.lists_sites() && shows_a_page(w) && self.page_behind(w).is_none()
    }

    /// The window `focus name` would bring forward: the first one with `name` in its title,
    /// else the first one of an app with that name.
    pub(super) fn window_called(&mut self, name: &str) -> Option<(WindowInfo, bool)> {
        let needle = name.trim().to_lowercase();
        if needle.is_empty() {
            return None;
        }
        let mut windows = self.windows();
        let titled = |w: &WindowInfo| w.title.to_lowercase().contains(&needle);
        if let Some(i) = windows.iter().position(titled) {
            return Some((windows.swap_remove(i), true));
        }
        let named = |w: &WindowInfo| {
            let app = w.app.trim_end_matches(".exe");
            !w.minor && !w.title.is_empty() && app.to_lowercase().contains(&needle)
        };
        let i = windows.iter().position(named)?;
        Some((windows.swap_remove(i), false))
    }

    /// The window `a` goes to. Keys, and controls named by their id, belong to the one in
    /// front; a click by pixel goes to whatever window is under it, and the rules must be
    /// about that one.
    pub(super) fn place(
        &mut self,
        a: &Action,
        landing: &Landing,
        front: Option<&Foreground>,
    ) -> std::result::Result<Place, String> {
        let here = Place::front(front);
        let by_pixel = match a {
            Action::Click { target, .. } => matches!(target, Target::Pixel(_)),
            Action::Type { target, .. } | Action::Scroll { target, .. } => {
                matches!(target, Some(Target::Pixel(_)))
            }
            Action::Drag { .. } => true,
            _ => false,
        };
        let mut place = here.clone();
        if !by_pixel {
            return Ok(place);
        }
        for p in &landing.points {
            place = self.place_at(*p, &here)?;
            if place.behind && self.opts.policy.hides(&place.app, &place.title) {
                let app = app_name(&place.app);
                return Err(format!(
                    "that point is in a window of {app}, and Wingmode stays out of it"
                ));
            }
        }
        Ok(place)
    }

    fn place_at(&mut self, p: Point, here: &Place) -> std::result::Result<Place, String> {
        let Some(w) = self.tree.window_at(p) else {
            return Ok(here.clone());
        };
        let handle = Some(w.handle);
        if w.front {
            return Ok(Place {
                handle,
                ..here.clone()
            });
        }
        // A menu or a dialog of the app in front.
        if w.minor && w.app == here.app {
            let titled = Some(w.title).filter(|t| !t.is_empty());
            return Ok(Place {
                title: titled.unwrap_or_else(|| here.title.clone()),
                handle,
                ..here.clone()
            });
        }
        if self.page_unknown(&w) {
            return Err(format!(
                "Wingmode cannot tell which page that window of {} shows: bring it forward with \
                 focus first",
                app_name(&w.app)
            ));
        }
        Ok(Place {
            behind: true,
            page: self.page_behind(&w),
            app: w.app,
            title: w.title,
            console: w.console,
            handle,
        })
    }

    /// After a hold: the window under the point must still be the one the person said yes to.
    pub(super) fn same_window(
        &mut self,
        then: &Place,
        landing: &Landing,
    ) -> std::result::Result<(), String> {
        let (Some(handle), Some(p)) = (then.handle, landing.points.last()) else {
            return Ok(());
        };
        match self.tree.window_at(*p) {
            Some(now) if now.handle == handle => Ok(()),
            _ => Err("another window came up there while waiting for approval".into()),
        }
    }

    /// The app of another window that lies over the control an action names.
    pub(super) fn covered(
        &mut self,
        landing: &Landing,
        front: Option<&Foreground>,
    ) -> Option<String> {
        let w = self.tree.window_at(*landing.points.last()?)?;
        let in_front = front.is_some_and(|f| f.app == w.app);
        if w.front || in_front || w.app.is_empty() {
            return None;
        }
        let kept_out =
            OWN_APPS.contains(&w.app.as_str()) || self.opts.policy.hides(&w.app, &w.title);
        (!w.minor || kept_out).then(|| app_name(&w.app))
    }
}

/// A browser's window behind the front one: its page is not in the snapshot.
fn shows_a_page(w: &WindowInfo) -> bool {
    BROWSERS.contains(&w.app.as_str()) && !w.front && !w.minor && !w.minimized
}
