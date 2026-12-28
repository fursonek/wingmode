//! The models on disk: where they live, whether they are there, and the download.
//!
//! Two packs, each downloaded only when the user asks: Parakeet (speech to text) and
//! Supertonic 3 (the voice Wingmode answers with).

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::{Result, err};

/// A model as sherpa-onnx publishes it: one `.tar.bz2` that unpacks to a folder called `name`.
#[derive(Debug, Clone, Copy)]
pub struct Pack {
    pub name: &'static str,
    pub url: &'static str,
    /// Size of the archive.
    pub bytes: u64,
    /// SHA-256 of the archive, as GitHub lists it: a file someone swapped is never loaded.
    pub sha256: &'static str,
    /// Files the engine needs.
    pub files: &'static [&'static str],
}

/// NVIDIA Parakeet TDT 0.6B v3, int8: 25 European languages, Polish included.
pub const PARAKEET: Pack = Pack {
    name: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
    bytes: 488_140_948,
    sha256: "45894326b0394a80b928be7f80dad937e94275acd0ebbd8de356c95f4d539f9d",
    files: &[
        "encoder.int8.onnx",
        "encoder.int8.weights",
        "decoder.int8.onnx",
        "joiner.int8.onnx",
        "tokens.txt",
    ],
};

/// Supertone's Supertonic 3, int8: 31 languages (English and Polish among them) read straight
/// from the text, no phonemizer.
pub const VOICE: Pack = Pack {
    name: "sherpa-onnx-supertonic-3-tts-int8-2026-05-11",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-supertonic-3-tts-int8-2026-05-11.tar.bz2",
    bytes: 128_774_318,
    sha256: "82fa96f91c4ef8abaae3a14a3f4153facf88bed821d1f7331cec2700f432c427",
    files: &[
        "duration_predictor.int8.onnx",
        "text_encoder.int8.onnx",
        "vector_estimator.int8.onnx",
        "vocoder.int8.onnx",
        "tts.json",
        "unicode_indexer.bin",
        "voice.bin",
    ],
};

pub const NAME: &str = PARAKEET.name;
pub const URL: &str = PARAKEET.url;
pub const BYTES: u64 = PARAKEET.bytes;
pub const FILES: &[&str] = PARAKEET.files;

/// `<data dir>/models`.
pub fn models_dir() -> Option<PathBuf> {
    wingmode_config::paths::data_dir().map(|d| d.join("models"))
}

/// Where Parakeet is (or would be) installed.
pub fn dir() -> Option<PathBuf> {
    pack_dir(&PARAKEET)
}

/// The Parakeet directory, if every file the recognizer needs is there.
pub fn installed() -> Option<PathBuf> {
    pack_installed(&PARAKEET)
}

pub fn pack_dir(pack: &Pack) -> Option<PathBuf> {
    models_dir().map(|d| d.join(pack.name))
}

pub fn pack_installed(pack: &Pack) -> Option<PathBuf> {
    pack_dir(pack).filter(|d| complete(d, pack.files))
}

fn complete(dir: &Path, files: &[&str]) -> bool {
    files.iter().all(|f| dir.join(f).is_file())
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

/// Download and unpack Parakeet. See [`install_pack`].
pub fn install(progress: impl FnMut(u64, u64), cancel: &AtomicBool) -> Result<PathBuf> {
    install_pack(&PARAKEET, progress, cancel)
}

/// Download, check and unpack a model. `progress(done, total)` is called as bytes arrive. A
/// dropped connection is picked up where it broke. Setting `cancel` stops the download and
/// leaves nothing behind.
pub fn install_pack(
    pack: &Pack,
    progress: impl FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let models = models_dir().ok_or_else(|| err("No data folder (LOCALAPPDATA is not set)."))?;
    install_from(
        |from| fetch(pack.url, from),
        pack,
        &models,
        progress,
        cancel,
    )
}

fn install_from(
    open: impl FnMut(u64) -> io::Result<Box<dyn Read>>,
    pack: &Pack,
    models: &Path,
    mut progress: impl FnMut(u64, u64),
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let target = models.join(pack.name);
    if complete(&target, pack.files) {
        return Ok(target);
    }
    fs::create_dir_all(models)
        .map_err(|e| err(format!("Could not create {}: {e}", models.display())))?;
    let partial = models.join(format!(".partial-{}", pack.name));
    let _ = fs::remove_dir_all(&partial);

    let result = (|| {
        let download = Download {
            open,
            body: None,
            hash: Sha256::new(),
            done: 0,
            total: pack.bytes,
            retries: RETRIES,
            progress: &mut progress,
            cancel,
        };
        let unzip =
            bzip2::read::MultiBzDecoder::new(io::BufReader::with_capacity(1 << 20, download));
        let mut archive = tar::Archive::new(unzip);
        archive.unpack(&partial).map_err(|e| failed(&e, cancel))?;
        // The archive ends before the file does; the digest covers all of it.
        let mut download = archive.into_inner().into_inner();
        io::copy(&mut download, &mut io::sink()).map_err(|e| failed(&e, cancel))?;
        if hex(&download.into_inner().hash.finalize()) != pack.sha256 {
            return Err(err(
                "The download is not the file Wingmode expects, so it was thrown away. Try again; \
                 if it keeps happening, update Wingmode.",
            ));
        }
        let unpacked = partial.join(pack.name);
        if !complete(&unpacked, pack.files) {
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

/// Remove the installed Parakeet.
pub fn uninstall() -> Result<()> {
    uninstall_pack(&PARAKEET)
}

pub fn uninstall_pack(pack: &Pack) -> Result<()> {
    match pack_dir(pack) {
        Some(d) if d.exists() => fs::remove_dir_all(&d)
            .map_err(|e| err(format!("Could not remove {}: {e}", d.display()))),
        _ => Ok(()),
    }
}

/// What a cancelled download reports, so the window can tell it from a failure.
pub const CANCELLED: &str = "Download cancelled.";

fn failed(e: &io::Error, cancel: &AtomicBool) -> crate::VoiceError {
    if cancel.load(Ordering::Relaxed) {
        err(CANCELLED)
    } else {
        err(format!("Download failed: {e}"))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The file at `url` from byte `from` on.
fn fetch(url: &str, from: u64) -> io::Result<Box<dyn Read>> {
    let mut req = ureq::get(url);
    if from > 0 {
        req = req.header("Range", format!("bytes={from}-"));
    }
    let resp = req.call().map_err(|e| match e {
        ureq::Error::StatusCode(416) => io::Error::new(
            io::ErrorKind::InvalidData,
            "the model file on the server has changed. Update Wingmode and try again",
        ),
        ureq::Error::StatusCode(code) if refuses(code) => io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the server refused the download (HTTP {code})"),
        ),
        e => io::Error::other(e),
    })?;
    if from > 0 && resp.status() != 206 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the server cannot resume a download",
        ));
    }
    let body = resp.into_body().into_with_config().limit(u64::MAX);
    Ok(Box::new(body.reader()))
}

/// A "no" from the server that trying again will not fix.
fn refuses(code: u16) -> bool {
    (400..500).contains(&code) && code != 408 && code != 429
}

/// Whether a broken connection is worth picking up again.
fn worth_retrying(e: &io::Error) -> bool {
    !matches!(
        e.kind(),
        io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput
    )
}

/// How many times a broken connection is picked up again without a byte arriving in between.
const RETRIES: u32 = 5;
/// The first wait before picking it up; each one after is twice as long.
const WAIT: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 500 });

/// A file being downloaded: counts and hashes what arrives, reconnects when the line drops.
struct Download<'a, O, F> {
    /// Opens the file from a given byte on.
    open: O,
    body: Option<Box<dyn Read>>,
    hash: Sha256,
    done: u64,
    total: u64,
    retries: u32,
    progress: &'a mut F,
    cancel: &'a AtomicBool,
}

impl<O, F> Download<'_, O, F>
where
    O: FnMut(u64) -> io::Result<Box<dyn Read>>,
{
    fn try_read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done >= self.total && self.body.is_none() {
            return Ok(0);
        }
        let body = match &mut self.body {
            Some(b) => b,
            none => none.insert((self.open)(self.done)?),
        };
        match body.read(buf)? {
            0 if self.done < self.total && !buf.is_empty() => {
                Err(io::ErrorKind::UnexpectedEof.into())
            }
            n => Ok(n),
        }
    }

    /// Sleeps before another try, waking early if the person cancels. False if they did.
    fn back_off(&self, wait: Duration) -> bool {
        let mut left = wait;
        while !left.is_zero() {
            if self.cancel.load(Ordering::Relaxed) {
                return false;
            }
            let step = left.min(Duration::from_millis(50));
            std::thread::sleep(step);
            left -= step;
        }
        !self.cancel.load(Ordering::Relaxed)
    }
}

impl<O, F> Read for Download<'_, O, F>
where
    O: FnMut(u64) -> io::Result<Box<dyn Read>>,
    F: FnMut(u64, u64),
{
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                // Not `Interrupted`: readers above take that for "read again".
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            match self.try_read(buf) {
                Ok(n) => {
                    if n > 0 {
                        self.retries = RETRIES;
                    }
                    self.hash.update(&buf[..n]);
                    self.done += n as u64;
                    (self.progress)(self.done, self.total.max(self.done));
                    return Ok(n);
                }
                Err(e) if self.retries == 0 || !worth_retrying(&e) => return Err(e),
                Err(e) => {
                    tracing::warn!("download broke at {} bytes: {e}", self.done);
                    self.body = None;
                    let tried = RETRIES - self.retries;
                    self.retries -= 1;
                    if !self.back_off(WAIT * 2u32.pow(tried)) {
                        return Err(io::ErrorKind::ConnectionAborted.into());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hands out `data`, but every connection breaks off after `part` bytes.
    fn flaky(data: &[u8], part: usize) -> impl FnMut(u64) -> io::Result<Box<dyn Read>> {
        let data = data.to_vec();
        move |from| {
            let from = from as usize;
            let to = (from + part).min(data.len());
            Ok(Box::new(io::Cursor::new(data[from..to].to_vec())) as Box<dyn Read>)
        }
    }

    fn download<'a, O, F>(
        open: O,
        total: u64,
        progress: &'a mut F,
        cancel: &'a AtomicBool,
    ) -> Download<'a, O, F> {
        Download {
            open,
            body: None,
            hash: Sha256::new(),
            done: 0,
            total,
            retries: RETRIES,
            progress,
            cancel,
        }
    }

    #[test]
    fn a_broken_download_goes_on_where_it_stopped() {
        let data: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
        let cancel = AtomicBool::new(false);
        let mut seen = 0;
        let mut progress = |d: u64, t: u64| {
            assert_eq!(t, 10_000);
            seen = d;
        };
        let mut r = download(flaky(&data, 3_000), 10_000, &mut progress, &cancel);
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, data);
        assert_eq!(hex(&r.hash.finalize()), hex(&Sha256::digest(&data)));
        assert_eq!(seen, 10_000);
    }

    #[test]
    fn a_dead_server_is_given_up_on() {
        let cancel = AtomicBool::new(false);
        let mut noop = |_: u64, _: u64| {};
        let mut calls = 0;
        let open = |_| {
            calls += 1;
            Err(io::Error::other("no route"))
        };
        let mut r = download(open, 10, &mut noop, &cancel);
        assert_eq!(r.read(&mut [0; 4]).unwrap_err().to_string(), "no route");
        assert_eq!(calls, RETRIES + 1);
    }

    #[test]
    fn a_refused_download_is_not_tried_again() {
        let cancel = AtomicBool::new(false);
        let mut noop = |_: u64, _: u64| {};
        let mut calls = 0;
        let open = |_: u64| {
            calls += 1;
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the model file changed",
            ))
        };
        let mut r = download(open, 10, &mut noop, &cancel);
        let e = r.read(&mut [0; 4]).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        assert_eq!(calls, 1);
    }

    #[test]
    fn cancelling_during_a_wait_ends_the_download() {
        let cancel = AtomicBool::new(false);
        let mut noop = |_: u64, _: u64| {};
        let mut calls = 0;
        let open = |_: u64| {
            calls += 1;
            cancel.store(true, Ordering::Relaxed);
            Err(io::Error::other("no route"))
        };
        let mut r = download(open, 10, &mut noop, &cancel);
        let e = r.read(&mut [0; 4]).unwrap_err();
        assert_eq!(calls, 1);
        assert_eq!(failed(&e, &cancel).to_string(), CANCELLED);
    }

    #[test]
    fn cancelling_ends_a_copy() {
        let data = vec![7u8; 10_000];
        let cancel = AtomicBool::new(true);
        let mut noop = |_: u64, _: u64| {};
        let mut r = download(flaky(&data, 10_000), 10_000, &mut noop, &cancel);
        // With `Interrupted` this would never return.
        let e = io::copy(&mut r, &mut io::sink()).unwrap_err();
        assert_eq!(failed(&e, &cancel).to_string(), "Download cancelled.");
    }

    #[test]
    fn a_pack_is_unpacked_only_when_its_digest_is_right() {
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        tar.append_data(&mut header, "tiny/voice.bin", &b"hello"[..])
            .unwrap();
        let mut bz = bzip2::read::BzEncoder::new(
            io::Cursor::new(tar.into_inner().unwrap()),
            bzip2::Compression::fast(),
        );
        let mut data = Vec::new();
        bz.read_to_end(&mut data).unwrap();
        let sum: &'static str = hex(&Sha256::digest(&data)).leak();
        let pack = Pack {
            name: "tiny",
            url: "",
            bytes: data.len() as u64,
            sha256: sum,
            files: &["voice.bin"],
        };
        let models = std::env::temp_dir().join(format!("wingmode-pack-{}", std::process::id()));
        let cancel = AtomicBool::new(false);

        let swapped = Pack {
            sha256: "00",
            ..pack
        };
        let r = install_from(flaky(&data, 40), &swapped, &models, |_, _| {}, &cancel);
        assert!(r.unwrap_err().to_string().contains("not the file"));
        assert_eq!(fs::read_dir(&models).unwrap().count(), 0, "left something");

        let dir = install_from(flaky(&data, 40), &pack, &models, |_, _| {}, &cancel).unwrap();
        assert_eq!(fs::read(dir.join("voice.bin")).unwrap(), b"hello");
        fs::remove_dir_all(&models).unwrap();
    }

    #[test]
    fn an_empty_folder_is_not_installed() {
        let tmp = std::env::temp_dir().join(format!("wingmode-voice-test-{}", std::process::id()));
        fs::create_dir_all(&tmp).unwrap();
        assert!(!complete(&tmp, FILES));
        for f in FILES {
            fs::write(tmp.join(f), b"x").unwrap();
        }
        assert!(complete(&tmp, FILES));
        assert!(!complete(&tmp, VOICE.files));
        fs::remove_dir_all(&tmp).unwrap();
    }
}
