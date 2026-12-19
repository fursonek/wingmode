//! What the app shows about the current flight, kept apart from how it is drawn.

use std::time::Instant;

use wingmode_core::Usage;

/// A line in the log, with the moment it arrived (rows fade in from then).
pub struct Line {
    pub text: String,
    pub at: Instant,
}

impl Line {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            at: Instant::now(),
        }
    }

    pub fn at(text: impl Into<String>, at: Instant) -> Self {
        Self {
            text: text.into(),
            at,
        }
    }
}

pub struct Waypoint {
    pub n: u32,
    pub text: String,
    pub actions: Vec<Line>,
    pub started: Instant,
    pub took: Option<f32>,
}

/// What the person can do about how a flight ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fix {
    /// A preview: run the same task for real.
    RunLive,
    TryAgain,
    OpenSettings,
}

#[derive(Clone)]
pub struct Ending {
    pub text: String,
    pub bad: bool,
    pub fix: Option<Fix>,
}

impl Ending {
    pub fn ok(text: impl Into<String>, fix: Option<Fix>) -> Self {
        Self {
            text: text.into(),
            bad: false,
            fix,
        }
    }
}

#[derive(Default)]
pub struct Log {
    pub task: String,
    pub model: String,
    pub live: bool,
    pub step: u32,
    pub max_steps: u32,
    pub started: Option<Instant>,
    pub ended: Option<f32>,
    pub waypoints: Vec<Waypoint>,
    /// Actions before the first waypoint, or a preview's planned lines.
    pub loose: Vec<Line>,
    pub said: Vec<Line>,
    pub usage: Usage,
    pub last_model_ms: u64,
    pub ending: Option<Ending>,
    /// The flight's number in the flight log.
    pub log_id: Option<i64>,
}

impl Log {
    pub fn finish_current(&mut self) {
        if let Some(w) = self.waypoints.last_mut()
            && w.took.is_none()
        {
            w.took = Some(w.started.elapsed().as_secs_f32());
        }
    }

    /// A preview's planned lines: `wp "…"` lines become waypoint rows, the rest their actions.
    pub fn show_plan(&mut self, lines: Vec<String>) {
        let now = Instant::now();
        for (i, line) in lines.into_iter().enumerate() {
            // Each planned line arrives a beat after the one before.
            let at = now + std::time::Duration::from_millis(45 * i as u64);
            let wp = line
                .strip_prefix("wp ")
                .map(|t| t.trim().trim_matches('"').to_string());
            match wp {
                Some(text) => {
                    let n = self.waypoints.len() as u32 + 1;
                    self.waypoints.push(Waypoint {
                        n,
                        text,
                        actions: Vec::new(),
                        started: at,
                        took: Some(0.0),
                    });
                }
                None => self.push_line(Line::at(line, at)),
            }
        }
    }

    pub fn push_action(&mut self, a: String) {
        self.push_line(Line::new(a));
    }

    fn push_line(&mut self, l: Line) {
        match self.waypoints.last_mut() {
            Some(w) => w.actions.push(l),
            None => self.loose.push(l),
        }
    }

    pub fn seconds(&self) -> Option<f32> {
        self.ended
            .or(self.started.map(|s| s.elapsed().as_secs_f32()))
    }

    /// The whole log as plain text, for the clipboard.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("Wingmode flight: {}\n", self.task));
        let mut meta = vec![self.model.clone()];
        meta.push(if self.live { "fly" } else { "preview" }.into());
        if let Some(s) = self.seconds() {
            meta.push(format!("{s:.1} s"));
        }
        if let Some(id) = self.log_id {
            meta.push(format!("log #{id}"));
        }
        out.push_str(&meta.join(" · "));
        out.push_str("\n\n");
        for l in &self.loose {
            out.push_str(&format!("  {}\n", l.text));
        }
        for w in &self.waypoints {
            out.push_str(&format!("WP {:02} {}\n", w.n, w.text));
            for a in &w.actions {
                out.push_str(&format!("  {}\n", a.text));
            }
        }
        for s in &self.said {
            out.push_str(&format!("> {}\n", s.text));
        }
        if let Some(e) = &self.ending {
            out.push_str(&format!("\n{}\n", e.text));
        }
        out
    }
}

/// Turns a flight's error into words a person can act on, and what would fix it.
pub fn friendly_error(e: &str) -> Ending {
    let l = e.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| l.contains(w));
    let (text, fix) = if has(&["no claude credential", "401", "authentication", "x-api-key"]) {
        (
            "Claude did not accept the API key. Add a working key in Settings.".to_string(),
            Some(Fix::OpenSettings),
        )
    } else if has(&["credit balance", "billing"]) {
        (
            "The Claude account is out of credit. Top it up at platform.claude.com, then try again."
                .into(),
            Some(Fix::TryAgain),
        )
    } else if has(&["429", "rate limit", "rate_limit"]) {
        (
            "Claude asked to slow down. Try again in a minute.".into(),
            Some(Fix::TryAgain),
        )
    } else if has(&["529", "overloaded"]) {
        (
            "Claude is busy right now. Try again in a minute.".into(),
            Some(Fix::TryAgain),
        )
    } else if has(&["connect", "dns", "timed out", "timeout", "network"]) {
        (
            "Could not reach Claude. Check the internet connection and try again.".into(),
            Some(Fix::TryAgain),
        )
    } else if has(&["screen capture"]) {
        (
            "Could not read the screen. Unlock the PC or wake the display, then try again.".into(),
            Some(Fix::TryAgain),
        )
    } else if has(&["not_found", "404", "model"]) && has(&["model"]) {
        (
            "This model is not available to the key. Pick another in Settings.".into(),
            Some(Fix::OpenSettings),
        )
    } else {
        (format!("Stopped: {e}"), Some(Fix::TryAgain))
    };
    Ending {
        text,
        bad: true,
        fix,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_point_at_a_fix() {
        let e = friendly_error("model request failed: Claude: 401 Unauthorized invalid x-api-key");
        assert_eq!(e.fix, Some(Fix::OpenSettings));
        let e = friendly_error("model request failed: Claude: error sending request: connect");
        assert_eq!(e.fix, Some(Fix::TryAgain));
        assert!(e.text.starts_with("Could not reach"));
        let e = friendly_error("something odd");
        assert_eq!(e.text, "Stopped: something odd");
    }

    #[test]
    fn plan_lines_become_waypoints() {
        let mut log = Log::default();
        log.show_plan(vec![
            "key win".into(),
            "wp \"Open Outlook\"".into(),
            "type \"outlook\"".into(),
        ]);
        assert_eq!(log.loose.len(), 1);
        assert_eq!(log.waypoints.len(), 1);
        assert_eq!(log.waypoints[0].actions[0].text, "type \"outlook\"");
        assert!(log.to_text().contains("WP 01 Open Outlook"));
    }
}
