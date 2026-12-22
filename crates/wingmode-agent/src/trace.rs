//! A detailed local record of one flight, for finding out why it went wrong: per step, what
//! the model was shown (the prompt text and the screenshot sent), what it replied, what ran
//! and what was refused. Written next to the flight log, never sent anywhere.
//!
//! Every write is best effort: a trace failure never stops a flight.

use std::path::{Path, PathBuf};

use serde_json::Value;
use wingmode_core::Action;

/// Where one flight's trace goes, or nowhere.
pub struct Trace {
    dir: Option<PathBuf>,
}

impl Trace {
    /// A trace that writes nothing.
    pub fn off() -> Self {
        Self { dir: None }
    }

    /// Creates `dir` and writes the flight's task and system prompt into it.
    pub fn open(dir: Option<&Path>, task: &str, system: &str) -> Self {
        let Some(dir) = dir else { return Self::off() };
        if let Err(e) = std::fs::create_dir_all(dir) {
            tracing::warn!("trace folder {}: {e}", dir.display());
            return Self::off();
        }
        let t = Self {
            dir: Some(dir.to_path_buf()),
        };
        t.write("task.txt", task.as_bytes());
        t.write("system.txt", system.as_bytes());
        t
    }

    pub fn is_on(&self) -> bool {
        self.dir.is_some()
    }

    /// The screenshot sent to the model this step (already masked).
    pub fn image(&self, step: u32, jpeg: &[u8]) {
        self.write(&format!("step-{step:02}.jpg"), jpeg);
    }

    /// Everything about one step, as JSON.
    pub fn step(&self, step: u32, record: &Value) {
        self.json(&format!("step-{step:02}.json"), record);
    }

    /// How the flight ended.
    pub fn end(&self, record: &Value) {
        self.json("end.json", record);
    }

    fn json(&self, name: &str, v: &Value) {
        if self.dir.is_none() {
            return;
        }
        match serde_json::to_vec_pretty(v) {
            Ok(bytes) => self.write(name, &bytes),
            Err(e) => tracing::warn!("trace {name}: {e}"),
        }
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let Some(dir) = &self.dir else { return };
        if let Err(e) = std::fs::write(dir.join(name), bytes) {
            tracing::warn!("trace {name}: {e}");
        }
    }
}

/// What stands in place of a password or a code.
pub(crate) const HIDDEN: &str = "(hidden)";
/// A shorter one is only taken out where it stands in quotes: "12" may be anywhere.
const SHORT: usize = 4;

/// `record` without the texts in `secrets`, as they were typed and as an action line or JSON
/// writes them.
pub(crate) fn without(secrets: &[String], mut record: Value) -> Value {
    fn walk(v: &mut Value, clean: &dyn Fn(&str) -> String) {
        match v {
            Value::String(s) => *s = clean(s),
            Value::Array(all) => all.iter_mut().for_each(|v| walk(v, clean)),
            Value::Object(all) => all.values_mut().for_each(|v| walk(v, clean)),
            _ => {}
        }
    }
    let mut forms: Vec<String> = Vec::new();
    // With the line break that sent it off, and without.
    let bare = |s: &String| s.trim_end_matches(['\n', '\r']).to_string();
    for s in secrets.iter().flat_map(|s| [s.clone(), bare(s)]) {
        if s.trim().is_empty() {
            continue;
        }
        let line = Action::Type {
            target: None,
            text: s.clone(),
        };
        let line = line.to_string();
        let json = Value::from(s.as_str()).to_string();
        for written in [line.trim_start_matches("type "), &json] {
            forms.push(written.to_string());
            if s.chars().count() >= SHORT {
                forms.push(written.trim_matches('"').to_string());
            }
        }
        if s.chars().count() >= SHORT {
            forms.push(s);
        }
    }
    if !forms.is_empty() {
        // The longest first, or a part of it would be left behind.
        forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
        walk(&mut record, &|text| {
            forms.iter().fold(text.to_string(), |t, f| {
                let quoted = f.starts_with('"') && f.len() > 1;
                let hidden = if quoted { "\"(hidden)\"" } else { HIDDEN };
                t.replace(f.as_str(), hidden)
            })
        });
    }
    record
}

/// Flight traces kept on disk; older ones are deleted when a flight starts.
const KEPT: usize = 30;

/// The folder for a new flight's trace, after making room for it. `None` when there is no
/// place for one.
pub fn new_folder(flight_id: Option<i64>) -> Option<PathBuf> {
    let root = root()?;
    prune(&root, KEPT - 1);
    let name = match flight_id {
        Some(id) => format!("flight-{id}"),
        None => format!(
            "flight-t{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs())
        ),
    };
    Some(root.join(name))
}

/// Where the traces are.
pub fn root() -> Option<PathBuf> {
    wingmode_config::paths::data_dir().map(|d| d.join("traces"))
}

/// Keeps the `keep` newest flight folders under `root` and deletes the rest.
pub fn prune(root: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    let mut dirs: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| {
            let at = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (at, e.path())
        })
        .collect();
    if dirs.len() <= keep {
        return;
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.0));
    for (_, d) in dirs.into_iter().skip(keep) {
        if let Err(e) = std::fs::remove_dir_all(&d) {
            tracing::warn!("old trace {}: {e}", d.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_hidden_however_it_was_written() {
        let hides = |typed: &str, reply: &str| {
            let r = without(&[typed.into()], serde_json::json!({ "reply": reply }));
            r["reply"].as_str().unwrap().to_string()
        };
        assert_eq!(hides("123", "type e4 \"123\""), "type e4 \"(hidden)\"");
        assert_eq!(hides("123\n", r#"type e4 "123\n""#), "type e4 \"(hidden)\"");
        assert_eq!(hides("4711\n", "the code is 4711"), "the code is (hidden)");
        // Too short to tell from any other number.
        assert_eq!(hides("12", "click @12,40"), "click @12,40");
    }

    #[test]
    fn writes_steps_and_keeps_the_newest_flights() {
        let root = std::env::temp_dir().join(format!("wm-trace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for n in 0..4 {
            let t = Trace::open(Some(&root.join(format!("f{n}"))), "task", "system");
            assert!(t.is_on());
            t.step(1, &serde_json::json!({"reply": "done"}));
            t.image(1, &[0xff, 0xd8]);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let f3 = root.join("f3");
        assert!(f3.join("step-01.json").exists());
        assert!(f3.join("step-01.jpg").exists());
        assert_eq!(
            std::fs::read_to_string(f3.join("task.txt")).unwrap(),
            "task"
        );
        prune(&root, 2);
        let left: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().collect();
        assert_eq!(left.len(), 2);
        assert!(f3.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
