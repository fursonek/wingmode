//! The Parakeet model on disk: where it lives, whether it is there, and the download.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{Result, err};

/// The sherpa-onnx export of NVIDIA Parakeet TDT 0.6B v3, int8.
pub const NAME: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
pub const URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2";
/// Size of the archive, for progress when the server sends no length.
pub const BYTES: u64 = 488_251_891;
/// Files the recognizer needs.
pub const FILES: [&str; 4] = [
    "encoder.int8.onnx",
    "decoder.int8.onnx",
    "joiner.int8.onnx",
    "tokens.txt",
];

/// `<data dir>/models`.
pub fn models_dir() -> Option<PathBuf> {
    wingmode_config::paths::data_dir().map(|d| d.join("models"))
}

/// Where the model is (or would be) installed.
pub fn dir() -> Option<PathBuf> {
    models_dir().map(|d| d.join(NAME))
}

/// The model directory, if every file the recognizer needs is there.
pub fn installed() -> Option<PathBuf> {
    dir().filter(|d| complete(d))
}

fn complete(dir: &Path) -> bool {
    FILES.iter().all(|f| dir.join(f).is_file())
}

/// A sample recording shipped with the model, for tests without a microphone.
pub fn sample_wav() -> Option<PathBuf> {
    let dir = installed()?.join("test_wavs");
    let mut wavs: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "wav"))
        .collect();
    wavs.sort();
    wavs.into_iter().next()
}

/// Download and unpack the model. `progress(done, total)` is called as bytes arrive.
/// Setting `cancel` stops the download and leaves nothing behind.
pub fn install(mut progress: impl FnMut(u64, u64), cancel: &AtomicBool) -> Result<PathBuf> {
    let models = models_dir().ok_or_else(|| err("No data folder (LOCALAPPDATA is not set)."))?;
    let target = models.join(NAME);
    if complete(&target) {
        return Ok(target);
    }
    fs::create_dir_all(&models)
        .map_err(|e| err(format!("Could not create {}: {e}", models.display())))?;
    let partial = models.join(format!(".partial-{NAME}"));
    let _ = fs::remove_dir_all(&partial);

    let result = (|| {
        let resp = ureq::get(URL)
            .call()
            .map_err(|e| err(format!("Download failed: {e}")))?;
        let total = resp.body().content_length().unwrap_or(BYTES);
        let body = resp.into_body().into_with_config().limit(u64::MAX).reader();
        let counted = Counted {
            inner: body,
            done: 0,
            total,
            progress: &mut progress,
            cancel,
        };
        let unzip =
            bzip2::read::MultiBzDecoder::new(io::BufReader::with_capacity(1 << 20, counted));
        tar::Archive::new(unzip).unpack(&partial).map_err(|e| {
            if e.kind() == io::ErrorKind::Interrupted {
                err("Download cancelled.")
            } else {
                err(format!("Download failed: {e}"))
            }
        })?;
        let unpacked = partial.join(NAME);
        if !complete(&unpacked) {
            return Err(err("The download is missing model files."));
        }
        let _ = fs::remove_dir_all(&target);
        fs::rename(&unpacked, &target)
            .map_err(|e| err(format!("Could not move the model into place: {e}")))?;
        Ok(target.clone())
    })();
    let _ = fs::remove_dir_all(&partial);
    result
}

/// Remove the installed model.
pub fn uninstall() -> Result<()> {
    match dir() {
        Some(d) if d.exists() => fs::remove_dir_all(&d)
            .map_err(|e| err(format!("Could not remove {}: {e}", d.display()))),
        _ => Ok(()),
    }
}

struct Counted<'a, R, F> {
    inner: R,
    done: u64,
    total: u64,
    progress: &'a mut F,
    cancel: &'a AtomicBool,
}

impl<R: Read, F: FnMut(u64, u64)> Read for Counted<'_, R, F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.done += n as u64;
        (self.progress)(self.done, self.total.max(self.done));
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counted_reports_progress_and_cancels() {
        let data = vec![7u8; 10_000];
        let cancel = AtomicBool::new(false);
        let mut seen = 0;
        let mut progress = |d: u64, t: u64| {
            assert_eq!(t, 10_000);
            seen = d;
        };
        let mut r = Counted {
            inner: &data[..],
            done: 0,
            total: 10_000,
            progress: &mut progress,
            cancel: &cancel,
        };
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!((out.len(), r.done), (10_000, 10_000));
        assert_eq!(seen, 10_000);

        cancel.store(true, Ordering::Relaxed);
        let mut noop = |_: u64, _: u64| {};
        let mut r = Counted {
            inner: &data[..],
            done: 0,
            total: 10_000,
            progress: &mut noop,
            cancel: &cancel,
        };
        assert_eq!(
            r.read(&mut [0u8; 16]).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
    }

    #[test]
    fn an_empty_folder_is_not_installed() {
        let tmp = std::env::temp_dir().join(format!("wingmode-voice-test-{}", std::process::id()));
        fs::create_dir_all(&tmp).unwrap();
        assert!(!complete(&tmp));
        for f in FILES {
            fs::write(tmp.join(f), b"x").unwrap();
        }
        assert!(complete(&tmp));
        fs::remove_dir_all(&tmp).unwrap();
    }
}
