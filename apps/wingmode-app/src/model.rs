//! What the app shows about the current flight, kept apart from how it is drawn.

use std::time::Instant;

use wingmode_core::{Error, Price, Trouble, Usage};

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

/// A line of a plan: a step begins, or something is done in it.
pub enum PlanLine {
    Step(String),
    Act(String),
}

#[derive(Default)]
pub struct Log {
    pub task: String,
    pub model: String,
    pub live: bool,
    pub step: u32,
    pub started: Option<Instant>,
    pub ended: Option<f32>,
    pub waypoints: Vec<Waypoint>,
    /// Actions before the first waypoint, or a preview's planned lines.
    pub loose: Vec<Line>,
    pub said: Vec<Line>,
    /// What the model told the person at the end (see `FlightReport::answer`).
    pub answer: String,
    /// Why Wingmode itself ended a hold or a flight, when nobody else says so.
    pub why: Option<String>,
    pub usage: Usage,
    /// What the model charges, if Wingmode knows.
    pub price: Option<Price>,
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

    /// What a preview would do, without having done it.
    pub fn show_plan(&mut self, lines: Vec<PlanLine>) {
        let now = Instant::now();
        for (i, line) in lines.into_iter().enumerate() {
            // Each planned line arrives a beat after the one before.
            let at = now + std::time::Duration::from_millis(45 * i as u64);
            match line {
                PlanLine::Step(text) => {
                    let n = self.waypoints.len() as u32 + 1;
                    self.waypoints.push(Waypoint {
                        n,
                        text,
                        actions: Vec::new(),
                        started: at,
                        took: Some(0.0),
                    });
                }
                PlanLine::Act(text) => self.push_line(Line::at(text, at)),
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

    /// What the flight has cost so far, such as `$0.0021`.
    pub fn cost(&self) -> Option<String> {
        let price = self.price?;
        (self.usage.input_tokens > 0).then(|| dollars(price.cost(self.usage)))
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
            out.push_str(&format!("{}. {}\n", w.n, w.text));
            for a in &w.actions {
                out.push_str(&format!("  {}\n", a.text));
            }
        }
        if let Some(e) = &self.ending {
            out.push_str(&format!("\n{}\n", e.text));
        }
        if !self.answer.is_empty() {
            out.push_str(&format!("\n{}\n", self.answer));
        }
        out
    }
}

/// What to say out loud of an answer: a short one whole, of a long one its first sentences. The
/// rest is there to read.
pub fn aloud(answer: &str) -> &str {
    const MAX: usize = 280;
    if answer.chars().nth(MAX).is_none() {
        return answer;
    }
    let first = answer.split("\n\n").next().unwrap_or(answer);
    let Some((max, _)) = first.char_indices().nth(MAX) else {
        return first;
    };
    let start = &first[..max];
    match start.rfind(['.', '?', '!', '…', '。']) {
        Some(at) => &start[..at + start[at..].chars().next().map_or(1, char::len_utf8)],
        None => start.rsplit_once(' ').map_or(start, |(words, _)| words),
    }
}

/// `text`, or its first `max` characters.
pub fn shortened(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", text[..at].trim_end()),
        None => text.to_string(),
    }
}

/// A small amount in dollars: four decimals below ten cents, two above.
pub fn dollars(usd: f64) -> String {
    if usd < 0.1 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.2}")
    }
}

/// How a flight that failed ends: what went wrong, and what would fix it.
pub fn error_ending(e: &Error) -> Ending {
    let (text, fix) = match e {
        Error::Service(s) => (
            s.text.clone(),
            match s.trouble {
                Trouble::Key | Trouble::Model => Fix::OpenSettings,
                _ => Fix::TryAgain,
            },
        ),
        Error::Capture(_) => (
            "Could not read the screen. Unlock the PC or wake the display, then try again.".into(),
            Fix::TryAgain,
        ),
        // "Local only is on, …" and the like are about the settings.
        Error::Other(m) if m.contains("Settings") => (m.clone(), Fix::OpenSettings),
        e => (format!("Stopped: {e}"), Fix::TryAgain),
    };
    Ending {
        text,
        bad: true,
        fix: Some(fix),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_point_at_a_fix() {
        use wingmode_core::ServiceError;
        let service = |t| error_ending(&ServiceError::new("Gemini", t, "HTTP").into());
        let e = service(Trouble::Key);
        assert_eq!(e.fix, Some(Fix::OpenSettings));
        assert!(e.text.starts_with("Gemini did not accept"), "{}", e.text);
        assert_eq!(service(Trouble::Unreachable).fix, Some(Fix::TryAgain));
        let e = error_ending(&Error::Other("something odd".into()));
        assert_eq!(e.text, "Stopped: something odd");
        let e = error_ending(&Error::Capture("DXGI_ERROR_ACCESS_LOST".into()));
        assert!(e.text.starts_with("Could not read the screen"));
    }

    #[test]
    fn a_long_answer_is_not_read_out_whole() {
        assert_eq!(
            aloud("Done. The list is saved."),
            "Done. The list is saved."
        );
        let mail = format!("Here is the draft.\n\n{}", "Hi Marta. ".repeat(60));
        assert_eq!(aloud(&mail), "Here is the draft.");
        let block = "Zażółć gęślą jaźń. ".repeat(60);
        let said = aloud(&block);
        assert!(
            said.ends_with("jaźń.") && said.chars().count() <= 280,
            "{said}"
        );
        let endless = "słowo ".repeat(200);
        assert!(aloud(&endless).ends_with("słowo"));
        assert_eq!(shortened("Zażółć", 3), "Zaż…");
        assert_eq!(shortened("Zażółć", 6), "Zażółć");
    }

    #[test]
    fn what_a_flight_cost() {
        let mut log = Log {
            usage: Usage {
                input_tokens: 10_000,
                cached_input_tokens: 0,
                output_tokens: 1_000,
            },
            ..Log::default()
        };
        assert_eq!(log.cost(), None);
        log.price = Some(Price {
            input: 0.10,
            cached_input: 0.01,
            output: 0.50,
        });
        assert_eq!(log.cost().as_deref(), Some("$0.0015"));
        assert_eq!(dollars(1.234), "$1.23");
    }

    #[test]
    fn plan_lines_become_waypoints() {
        let mut log = Log::default();
        log.show_plan(vec![
            PlanLine::Act("Presses Win".into()),
            PlanLine::Step("Open Outlook".into()),
            PlanLine::Act("Types “outlook”".into()),
        ]);
        assert_eq!(log.loose.len(), 1);
        assert_eq!(log.waypoints.len(), 1);
        assert_eq!(log.waypoints[0].actions[0].text, "Types “outlook”");
        assert!(log.to_text().contains("1. Open Outlook"));
    }
}
