//! One measured thing, on the terminal and in the report files.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::term::{muted, percentiles, volt};

/// What was measured, next to what the plan asks for (its section 1.4).
#[derive(Debug, Clone)]
pub struct Row {
    name: String,
    unit: &'static str,
    p50: f64,
    /// Missing for things that are measured once.
    p95: Option<f64>,
    n: usize,
    /// The most `p50` may be.
    target: Option<f64>,
    note: String,
}

impl Row {
    /// Times in milliseconds.
    pub fn of(name: &str, mut samples: Vec<f64>) -> Self {
        let (p50, p95) = percentiles(&mut samples);
        Self {
            name: name.into(),
            unit: "ms",
            p50,
            p95: Some(p95),
            n: samples.len(),
            target: None,
            note: String::new(),
        }
    }

    pub fn one(name: &str, unit: &'static str, value: f64) -> Self {
        Self {
            unit,
            p50: value,
            p95: None,
            n: 1,
            ..Self::of(name, Vec::new())
        }
    }

    pub fn target(mut self, most: f64) -> Self {
        self.target = Some(most);
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = note.into();
        self
    }

    fn value(&self, v: f64) -> String {
        match v {
            v if v >= 100.0 => format!("{v:.0} {}", self.unit),
            v if v >= 10.0 => format!("{v:.1} {}", self.unit),
            v => format!("{v:.2} {}", self.unit),
        }
    }

    fn met(&self) -> Option<bool> {
        self.target.map(|t| self.p50 <= t)
    }
}

impl fmt::Display for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "  {:<40} {:>9}", self.name, self.value(self.p50))?;
        match self.p95 {
            Some(p) => write!(f, "  p95 {:>9}", self.value(p))?,
            None => write!(f, "  {:13}", "")?,
        }
        if let Some(t) = self.target {
            let verdict = if self.met() == Some(true) {
                volt("met")
            } else {
                "missed".into()
            };
            let t = format!("target {}", self.value(t));
            write!(f, "  {} {verdict}", muted(&t))?;
        }
        if !self.note.is_empty() {
            write!(f, "  {}", muted(&self.note))?;
        }
        Ok(())
    }
}

/// `2026-12-21`, in UTC.
fn date(at: SystemTime) -> String {
    let days = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 86_400;
    // Days since 0000-03-01, in 400-year eras (Howard Hinnant's civil_from_days).
    let z = days as i64 + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year}-{month:02}-{day:02}")
}

/// The commit in the current folder, if that is Wingmode's source.
fn commit() -> Option<String> {
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    if !Path::new("crates/wingmode-core").exists() {
        return None;
    }
    let hash = git(&["rev-parse", "--short", "HEAD"])?;
    let changed = git(&["status", "--porcelain"]).is_some_and(|s| !s.is_empty());
    Some(if changed {
        format!("{hash}, with changes")
    } else {
        hash
    })
}

/// What it ran on. Nothing here names the person or the computer.
fn machine() -> Vec<(&'static str, String)> {
    let mut m = Vec::new();
    #[cfg(windows)]
    {
        m.push(("System", wingmode_capture::os_description()));
        if let Some(cpu) = wingmode_capture::cpu_name() {
            m.push(("Processor", cpu));
        }
        m.push((
            "Memory",
            format!("{:.0} GB", wingmode_capture::memory_bytes() as f64 / 1e9),
        ));
    }
    m.push(("Wingmode", env!("CARGO_PKG_VERSION").into()));
    if let Some(c) = commit() {
        m.push(("Commit", c));
    }
    m
}

/// Writes `<date>.md` and `<date>.json` into `dir`; a second run on one day replaces them.
pub fn write(dir: &Path, rows: &[Row]) -> anyhow::Result<[PathBuf; 2]> {
    std::fs::create_dir_all(dir)?;
    let (date, machine) = (date(SystemTime::now()), machine());
    let files = [
        dir.join(format!("{date}.md")),
        dir.join(format!("{date}.json")),
    ];
    std::fs::write(&files[0], markdown(&date, &machine, rows))?;
    std::fs::write(&files[1], json(&date, &machine, rows)?)?;
    Ok(files)
}

fn markdown(date: &str, machine: &[(&str, String)], rows: &[Row]) -> String {
    let mut s = format!("# Wingmode benchmarks, {date}\n\n");
    for (name, value) in machine {
        s.push_str(&format!("- {name}: {value}\n"));
    }
    s.push_str(
        "\nMeasured with `wingmode bench all` on a desktop in use. Half of the runs were faster \
         than p50, and 95 of 100 were faster than p95. Targets are for p50.\n\n\
         | What | p50 | p95 | Target | | Runs | Notes |\n|---|---:|---:|---:|---|---:|---|\n",
    );
    for r in rows {
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {} |\n",
            r.name,
            r.value(r.p50),
            r.p95.map(|p| r.value(p)).unwrap_or_default(),
            r.target
                .map(|t| format!("≤ {t} {}", r.unit))
                .unwrap_or_default(),
            match r.met() {
                Some(true) => "met",
                Some(false) => "**missed**",
                None => "",
            },
            r.n,
            r.note.replace('|', "/"),
        ));
    }
    s
}

fn json(date: &str, machine: &[(&str, String)], rows: &[Row]) -> anyhow::Result<String> {
    let rows: Vec<_> = rows
        .iter()
        .map(|r| {
            serde_json::json!({
                "name": r.name, "unit": r.unit, "p50": r.p50, "p95": r.p95,
                "runs": r.n, "target_p50": r.target, "note": r.note,
            })
        })
        .collect();
    let machine: serde_json::Map<_, _> = machine
        .iter()
        .map(|(k, v)| (k.to_lowercase(), v.clone().into()))
        .collect();
    let mut s = serde_json::to_string_pretty(&serde_json::json!({
        "date": date, "machine": machine, "rows": rows,
    }))?;
    s.push('\n');
    Ok(s)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn dates() {
        for (secs, want) in [
            (0, "1970-01-01"),
            (951_782_400, "2000-02-29"),
            (1_798_675_199, "2026-12-30"),
            (1_798_761_600, "2027-01-01"),
        ] {
            assert_eq!(date(UNIX_EPOCH + Duration::from_secs(secs)), want);
        }
    }

    #[test]
    fn misses_are_in_the_table_too() {
        let rows = [
            Row::of("Fast", vec![3.0, 1.0, 2.0]).target(4.0),
            Row::one("Big", "MB", 30.0).target(25.0).note("a|b"),
        ];
        let md = markdown("2026-12-21", &[("System", "x".into())], &rows);
        assert!(
            md.contains("| Fast | 2.00 ms | 3.00 ms | ≤ 4 ms | met | 3 |  |"),
            "{md}"
        );
        assert!(
            md.contains("| Big | 30.0 MB |  | ≤ 25 MB | **missed** | 1 | a/b |"),
            "{md}"
        );
        assert!(json("d", &[], &rows).unwrap().contains("\"p95\": null"));
    }
}
