//! Is this computer ready to fly, and where does data go. `wingmode doctor` prints these rows
//! and the app shows them in Settings.

use std::path::{Path, PathBuf};
use std::time::Instant;

use wingmode_config::{Secret, Settings, paths};
use wingmode_core::Result;
use wingmode_models::{KeyFrom, Setup};

/// How one check went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Good,
    /// Works, or is not needed, but the person may want to know.
    Note,
    /// Flying will not work well until this is fixed.
    Bad,
}

/// One row: what was looked at, and what was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub state: State,
    pub text: String,
}

impl Check {
    fn new(name: &'static str, state: State, text: impl Into<String>) -> Self {
        Self {
            name,
            state,
            text: text.into(),
        }
    }

    fn good(name: &'static str, text: impl Into<String>) -> Self {
        Self::new(name, State::Good, text)
    }

    fn note(name: &'static str, text: impl Into<String>) -> Self {
        Self::new(name, State::Note, text)
    }

    fn bad(name: &'static str, text: impl Into<String>) -> Self {
        Self::new(name, State::Bad, text)
    }
}

/// Every check, one after the other. `online` also asks the model service whether the key
/// works. Takes up to a few seconds; the caller must not have a screen capture open.
pub fn checks(setup: &Result<Setup>, online: bool) -> Vec<Check> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        out.push(Check::good("System", wingmode_capture::os_description()));
        out.push(monitors());
        out.push(screen());
        out.push(windows());
        out.push(apps());
        out.push(input());
    }
    out.push(voice());
    out.push(model(setup, online));
    out
}

#[cfg(windows)]
fn monitors() -> Check {
    use wingmode_capture::DpiAwareness;
    const NAME: &str = "Monitors";
    let dpi = wingmode_capture::dpi_awareness();
    if dpi != DpiAwareness::PerMonitorV2 {
        return Check::bad(
            NAME,
            format!("scaling is {dpi} instead of PerMonitorV2: clicks may land off target"),
        );
    }
    match wingmode_capture::monitors() {
        Ok(m) if m.is_empty() => Check::bad(NAME, "no monitor is connected"),
        Ok(m) => Check::good(
            NAME,
            m.iter()
                .map(|m| {
                    format!(
                        "{}x{} at {}%",
                        m.bounds.w,
                        m.bounds.h,
                        (m.scale * 100.0).round()
                    )
                })
                .collect::<Vec<_>>()
                .join(", "),
        ),
        Err(e) => Check::bad(NAME, e.to_string()),
    }
}

#[cfg(windows)]
fn screen() -> Check {
    use wingmode_core::ScreenSource;
    const NAME: &str = "Screen";
    let t = Instant::now();
    match wingmode_capture::Following::open().and_then(|mut s| s.latest()) {
        Ok(f) => Check::good(
            NAME,
            format!(
                "read {}x{} in {} ms",
                f.width,
                f.height,
                t.elapsed().as_millis()
            ),
        ),
        Err(e) => Check::bad(NAME, format!("{e}. Unlock the PC or wake the display.")),
    }
}

/// UI Automation: what lets Wingmode read buttons and fields instead of only looking at them.
#[cfg(windows)]
fn windows() -> Check {
    use wingmode_core::UiTree;
    const NAME: &str = "Controls";
    let mut tree = match wingmode_a11y::UiaTree::new() {
        Ok(t) => t,
        Err(e) => {
            return Check::bad(
                NAME,
                format!("UI Automation is not available, so Wingmode sees screenshots only: {e}"),
            );
        }
    };
    let open = tree.windows().iter().filter(|w| !w.minor).count();
    let t = Instant::now();
    match tree.snapshot(std::time::Duration::from_millis(1500)) {
        Ok(s) => Check::good(
            NAME,
            format!(
                "{open} windows open, {} controls read in the front one in {} ms",
                s.elements.len(),
                t.elapsed().as_millis()
            ),
        ),
        // Nothing in front, such as a bare desktop, is not a fault.
        Err(e) => Check::note(
            NAME,
            format!("{open} windows open; the front one says: {e}"),
        ),
    }
}

#[cfg(windows)]
fn apps() -> Check {
    const NAME: &str = "Apps";
    let t = Instant::now();
    match wingmode_input::win::launch::installed_apps() {
        Ok(a) if a.is_empty() => Check::bad(NAME, "the Start menu lists no apps"),
        Ok(a) => Check::good(
            NAME,
            format!(
                "{} in the Start menu, listed in {} ms",
                a.len(),
                t.elapsed().as_millis()
            ),
        ),
        Err(e) => Check::bad(NAME, e.to_string()),
    }
}

#[cfg(windows)]
fn input() -> Check {
    const NAME: &str = "Mouse and keys";
    match wingmode_input::foreground() {
        Some(f) if f.elevated => Check::note(
            NAME,
            format!(
                "{} runs as administrator: Windows keeps Wingmode's clicks out of it",
                f.app
            ),
        ),
        _ => Check::good(NAME, "ready; Esc twice takes the controls back"),
    }
}

fn voice() -> Check {
    use wingmode_voice::model::{BANGLA_STT, BANGLA_VOICE, VOICE, active, pack_installed};
    const NAME: &str = "Voice";
    let active = active();
    let is_bn = active.name == BANGLA_STT.name;
    let hears = pack_installed(active).is_some();
    if is_bn {
        let speaks = pack_installed(&BANGLA_VOICE).is_some();
        return match (hears, speaks) {
            (true, true) => Check::good(
                NAME,
                "hears Bangla and English speech and answers with the Bengali voice",
            ),
            (true, false) => Check::good(
                NAME,
                "hears Bangla and English speech; Bengali voice is not downloaded",
            ),
            (false, _) => Check::note(NAME, "speech to text is not installed; typing works"),
        };
    }
    let speaks = pack_installed(&VOICE).is_some();
    match (hears, speaks) {
        (true, true) => Check::good(NAME, "hears you and answers with the natural voice"),
        (true, false) => Check::good(NAME, "hears you and answers with a Windows voice"),
        (false, _) => Check::note(NAME, "speech to text is not installed; typing works"),
    }
}

fn model(setup: &Result<Setup>, online: bool) -> Check {
    const NAME: &str = "Model";
    let s = match setup {
        Ok(s) => s,
        Err(e) => return Check::bad(NAME, e.to_string()),
    };
    let label = |model: &str| format!("{} · {model} · effort {}", s.name, s.effort);
    let provider = match s.connect() {
        Ok(p) => p,
        Err(e) => return Check::bad(NAME, e.to_string()),
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => return Check::bad(NAME, e.to_string()),
    };
    let key = match s.key_from {
        KeyFrom::Environment => "key from the environment",
        KeyFrom::Stored => "stored key",
        KeyFrom::Nowhere if s.is_local() => "no key needed",
        KeyFrom::Nowhere => match rt.block_on(provider.check_credentials()) {
            Ok(()) => "signed in with `ant auth login`",
            Err(e) => return Check::bad(NAME, e.to_string()),
        },
    };
    if !online {
        return Check::good(NAME, format!("{} · {key}, not tried yet", label(&s.model)));
    }
    let t = Instant::now();
    match rt.block_on(provider.test_key()) {
        Ok(()) => Check::good(
            NAME,
            format!(
                "{} · {key}, answered in {} ms",
                label(provider.model()),
                t.elapsed().as_millis()
            ),
        ),
        Err(e) => Check::bad(NAME, e.to_string()),
    }
}

/// What leaves this computer, in sentences for the person.
pub fn leaves(settings: &Settings, setup: &Result<Setup>) -> Vec<(&'static str, String)> {
    let model = match setup {
        Ok(s) if s.is_local() => format!(
            "Nothing: {} answers on this computer or your own network.",
            s.host()
        ),
        Ok(s) if s.local_only => {
            "Nothing: Local only is on, so flights with this model are refused.".into()
        }
        Ok(s) => format!(
            "While a flight runs, your request, the text of windows and screenshots go to {}. Password fields, password managers and your never-touch list are left out.",
            s.host()
        ),
        Err(e) => e.to_string(),
    };
    let mut all = vec![
        ("Model", model),
        (
            "Voice",
            "Nothing: speech is recognised and spoken on this computer.".into(),
        ),
    ];
    let servers: Vec<&str> = settings
        .mcp_servers
        .iter()
        .filter(|(_, s)| !s.off)
        .map(|(name, _)| name.as_str())
        .collect();
    if !servers.is_empty() {
        all.push((
            "Tools",
            format!(
                "A tool call goes to its server, which may pass it on, and the answer goes to the model. You added {}.",
                servers.join(", ")
            ),
        ));
    }
    all.push(("Telemetry", "None, and there is no account.".into()));
    all
}

/// Something Wingmode keeps on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub name: &'static str,
    pub what: String,
    /// Where it is, for things that are files.
    pub path: Option<PathBuf>,
    pub bytes: u64,
}

/// What stays on this computer, and where.
pub fn stays(settings: &Settings) -> Vec<Kept> {
    let kept = |name, path: Option<PathBuf>, what: &str| {
        path.map(|p| Kept {
            name,
            what: what.into(),
            bytes: size(&p),
            path: Some(p),
        })
    };
    let stored: Vec<&str> = Secret::ALL
        .into_iter()
        .filter(|s| matches!(s.get(), Ok(Some(_))))
        .map(|s| wingmode_models::catalog::provider(s.name()).name)
        .collect();
    [
        kept(
            "Flight log",
            paths::flight_log(),
            "what each flight did and who approved it",
        ),
        kept(
            "Traces",
            wingmode_agent::trace::root(),
            if settings.traces {
                "screenshots and replies of the last 30 flights"
            } else {
                "off; what is left from earlier flights"
            },
        ),
        kept(
            "Voice",
            wingmode_voice::model::models_dir(),
            "the voice models",
        ),
        kept("Settings", paths::settings_file(), "your choices, no keys"),
        kept(
            "App log",
            paths::app_log(),
            "what the app noticed while it ran, to send with a bug report",
        ),
        Some(Kept {
            name: "Keys",
            what: if stored.is_empty() {
                "none stored".into()
            } else {
                format!(
                    "{} in Windows Credential Manager, encrypted for your account",
                    stored.join(", ")
                )
            },
            path: None,
            bytes: 0,
        }),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The size of a file, or of everything in a folder. Links are not followed.
fn size(p: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(p) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(p).map_or(0, |d| d.flatten().map(|e| size(&e.path())).sum())
}

/// "104 KB", "6.5 MB".
pub fn human_size(bytes: u64) -> String {
    match bytes {
        0 => "nothing yet".into(),
        b if b < 1 << 20 => format!("{} KB", b.div_ceil(1024)),
        b => format!("{:.1} MB", b as f64 / f64::from(1 << 20)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup(provider: &str, local_only: bool) -> Result<Setup> {
        Setup::new(&Settings {
            provider: provider.into(),
            local_only,
            ..Settings::default()
        })
    }

    #[test]
    fn local_models_send_nothing() {
        assert!(
            leaves(&Settings::default(), &setup("local", false))[0]
                .1
                .starts_with("Nothing")
        );
        assert!(
            leaves(&Settings::default(), &setup("openai", true))[0]
                .1
                .starts_with("Nothing")
        );
        assert!(
            leaves(&Settings::default(), &setup("openai", false))[0]
                .1
                .contains("api.openai.com")
        );
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(0), "nothing yet");
        assert_eq!(human_size(1), "1 KB");
        assert_eq!(human_size(3 << 20), "3.0 MB");
        let dir = std::env::temp_dir().join(format!("wingmode-doctor-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("a")).unwrap();
        std::fs::write(dir.join("a/one"), [0; 10]).unwrap();
        std::fs::write(dir.join("two"), [0; 5]).unwrap();
        assert_eq!(size(&dir), 15);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(size(&dir), 0);
    }
}
