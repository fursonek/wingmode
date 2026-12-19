use std::process::ExitCode;
use std::time::Instant;

use wingmode_core::ScreenSource;

use crate::platform;
use crate::term::{danger, ice, muted, volt};

fn row(label: &str, value: &str) {
    println!("  {}  {value}", muted(&format!("{label:<9}")));
}

pub fn run() -> anyhow::Result<ExitCode> {
    println!(
        "{} {}",
        volt("WINGMODE"),
        muted(concat!("doctor · v", env!("CARGO_PKG_VERSION")))
    );
    let mut ok = true;

    #[cfg(windows)]
    {
        row("OS", &wingmode_capture::os_description());
        let dpi = wingmode_capture::dpi_awareness();
        let dpi_text = dpi.to_string();
        row(
            "DPI",
            &if dpi == wingmode_capture::DpiAwareness::PerMonitorV2 {
                dpi_text
            } else {
                ok = false;
                danger(&format!(
                    "{dpi_text} (expected PerMonitorV2: clicks may land off target)"
                ))
            },
        );
        match wingmode_capture::monitors() {
            Ok(mons) => {
                for m in &mons {
                    let b = m.bounds;
                    row(
                        if m.id.0 == 0 { "Monitors" } else { "" },
                        &format!(
                            "{}  {}  {}x{} at {},{}  scale {:.2}{}",
                            ice(&format!("[{}]", m.id.0)),
                            m.name,
                            b.w,
                            b.h,
                            b.x,
                            b.y,
                            m.scale,
                            if m.primary { "  primary" } else { "" }
                        ),
                    );
                }
            }
            Err(e) => {
                ok = false;
                row("Monitors", &danger(&e.to_string()));
            }
        }
        let vd = wingmode_input::virtual_desktop();
        row(
            "Desktop",
            &format!("{}x{} at {},{} (all monitors)", vd.w, vd.h, vd.x, vd.y),
        );
    }

    let t = Instant::now();
    match platform::screen(None).and_then(|mut s| Ok(s.latest()?)) {
        Ok(f) => row(
            "Capture",
            &format!(
                "ok  {}x{} frame in {} ms",
                f.width,
                f.height,
                t.elapsed().as_millis()
            ),
        ),
        Err(e) => {
            ok = false;
            row("Capture", &danger(&format!("{e:#}")));
        }
    }
    row(
        "Input",
        if cfg!(windows) {
            "SendInput, events tagged"
        } else {
            "unsupported"
        },
    );

    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    match wingmode_models::kind_from_env() {
        Ok(wingmode_models::ProviderKind::Claude) => {
            let mut cfg = wingmode_models::ClaudeConfig::from_env();
            cfg.api_key = super::key::stored(wingmode_models::ProviderKind::Claude);
            let source = if wingmode_models::anthropic::env_credential() {
                "from environment"
            } else if cfg.api_key.is_some() {
                "stored key"
            } else {
                "ant login"
            };
            let label = format!("Claude {} · effort {}", cfg.model, cfg.effort);
            let credential = wingmode_models::Claude::new(cfg).and_then(|c| {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| wingmode_core::Error::Other(e.to_string()))?
                    .block_on(c.check_credentials())
            });
            match credential {
                Ok(()) => row("Model", &format!("{label} · credential: {source}")),
                Err(_) => row(
                    "Model",
                    &format!(
                        "{label} · {}",
                        muted("no credential: run `wingmode key set claude`")
                    ),
                ),
            }
        }
        Ok(wingmode_models::ProviderKind::OpenAiCompat) => row(
            "Model",
            &format!(
                "OpenAI-compatible {} at {}  key {}",
                env("WINGMODE_MODEL").unwrap_or_else(|| "(WINGMODE_MODEL not set)".into()),
                env("WINGMODE_BASE_URL").unwrap_or_else(|| "(WINGMODE_BASE_URL not set)".into()),
                if env("WINGMODE_API_KEY").is_some()
                    || super::key::stored(wingmode_models::ProviderKind::OpenAiCompat).is_some()
                {
                    "set"
                } else {
                    "not set"
                }
            ),
        ),
        Err(e) => row("Model", &muted(&e.to_string())),
    }
    row(
        "Privacy",
        "no telemetry; screenshots go only to the model endpoint above",
    );
    Ok(if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}
