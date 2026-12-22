//! The command line of the app.

/// What `--help` says. `--demo`, `--monitor` and `--zoom` are for working on Wingmode itself.
const HELP: &str = "wingmode-app [options] [task]

A task starts right away. Without one, Wingmode waits for its shortcut.

--preview  Plan only: touch nothing in this run
--background  Start with only the Island
--no-autostart  Stop starting with Windows, and leave
--version  Show the version

For scripts there is the wingmode command.";

/// How the app was started: `wingmode-app [options] [task words]`.
#[derive(Default, Debug)]
pub struct Launch {
    /// Start this task right away.
    pub task: Option<String>,
    /// Show a made-up state, to look at it without flying. On the Island: idle, idle-hover,
    /// notice, voice, type, type-only, type-empty, recents, flying, hold, done, answer, preview, error. In the
    /// window: history, history-none, settings (settings-flight, settings-safety, …), voice-get,
    /// voice-download, welcome, welcome2, welcome3, welcome4.
    pub demo: Option<String>,
    /// Open on this monitor (as `wingmode doctor` numbers them), without taking focus.
    pub monitor: Option<usize>,
    /// Draw everything this many times as large, to see a demo as a dense display shows it.
    pub zoom: Option<f32>,
    /// Preview only for this run, whatever the settings say.
    pub preview: bool,
    /// Start in the tray, window hidden (how Windows starts it).
    pub background: bool,
    /// Take back "Start with Windows" and leave.
    pub no_autostart: bool,
}

impl Launch {
    /// Reads the options, up to the first word of a task. What it does not know is an error
    /// with words for the person: a mistyped option must never fly as a task.
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut l = Launch::default();
        let mut words = Vec::new();
        let mut args = args.into_iter();
        while let Some(a) = args.next() {
            match a.as_str() {
                _ if !words.is_empty() => words.push(a),
                "--demo" => l.demo = Some(args.next().unwrap_or_else(|| "flying".into())),
                "--monitor" => l.monitor = args.next().and_then(|n| n.parse().ok()),
                "--zoom" => l.zoom = args.next().and_then(|n| n.parse().ok()),
                "--preview" => l.preview = true,
                "--background" => l.background = true,
                "--no-autostart" => l.no_autostart = true,
                "--help" | "-h" | "/?" => return Err(HELP.into()),
                "--version" | "-V" => {
                    return Err(concat!("Wingmode ", env!("CARGO_PKG_VERSION")).into());
                }
                "--" => words.extend(args.by_ref()),
                _ if a.starts_with('-') => {
                    return Err(format!("There is no option {a}.\n\n{HELP}"));
                }
                _ => words.push(a),
            }
        }
        if !words.is_empty() {
            l.task = Some(words.join(" "));
        }
        Ok(l)
    }

    /// Opens beside the person's work: no focus, no shortcut, no tray.
    pub fn quiet(&self) -> bool {
        self.demo.is_some() || self.monitor.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::Launch;

    fn read(line: &[&str]) -> Result<Launch, String> {
        Launch::from_args(line.iter().map(|s| s.to_string()))
    }

    #[test]
    fn a_task_is_words_and_never_an_option() {
        let l = read(&["--preview", "Open", "Notepad"]).unwrap();
        assert_eq!(l.task.as_deref(), Some("Open Notepad"));
        assert!(l.preview);
        assert!(read(&[]).unwrap().task.is_none());
        for option in ["--help", "-h", "/?", "--version", "--live", "-x"] {
            assert!(read(&[option]).is_err(), "{option}");
        }
    }

    #[test]
    fn a_task_may_hold_dashes() {
        let l = read(&["Run", "git", "--version"]).unwrap();
        assert_eq!(l.task.as_deref(), Some("Run git --version"));
        let l = read(&["--", "--help", "me"]).unwrap();
        assert_eq!(l.task.as_deref(), Some("--help me"));
    }
}
