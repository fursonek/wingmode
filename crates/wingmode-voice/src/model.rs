//! The models on disk: where they live, whether they are there, and the download.
//!
//! Four packs, each downloaded only when the user asks: Parakeet (25 European languages) and
//! AI4Bharat IndicConformer (Bangla + English) for speech to text; Supertonic 3 and Indic Tiny
//! TTS Bengali (Female + Male) for speech output.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::{Result, err};

/// One file in a direct multi-file model pack.
#[derive(Debug, Clone, Copy)]
pub struct FileSpec {
    /// Relative path inside the model folder (uses `/` separators).
    pub path: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// A model as Wingmode fetches it: either one `.tar.bz2` archive (`url` set) or a list of
/// individually verified files (`spec` non-empty).
#[derive(Debug, Clone, Copy)]
pub struct Pack {
    pub name: &'static str,
    pub url: &'static str,
    /// Total download size.
    pub bytes: u64,
    /// SHA-256 of the archive (empty when `spec` is used).
    pub sha256: &'static str,
    /// Files the engine needs.
    pub files: &'static [&'static str],
    /// Individual file downloads when not shipped as one `.tar.bz2`.
    pub spec: &'static [FileSpec],
}

/// NVIDIA Parakeet TDT 0.6B v3, int8: 25 European languages, Polish included.
pub const PARAKEET: Pack = Pack {
    name: "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
    bytes: 488_251_891,
    sha256: "a2bc508667e1016024d4a335627c1f3d866a0b9e70a2279fed299b18e756e3d1",
    files: &[
        "encoder.int8.onnx",
        "decoder.int8.onnx",
        "joiner.int8.onnx",
        "tokens.txt",
    ],
    spec: &[],
};

const BANGLA_STT_FILES: &[FileSpec] = &[
    FileSpec {
        path: "model.int8.onnx",
        url: "https://huggingface.co/parismitaglobalsolutions/indicconformer-sherpa-onnx/resolve/main/bn/model.int8.onnx",
        bytes: 197_595_578,
        sha256: "e9120a534f69df065314be468bf15579f1b92a4cd8c07ad119b80b69244718a8",
    },
    FileSpec {
        path: "tokens.txt",
        url: "https://huggingface.co/parismitaglobalsolutions/indicconformer-sherpa-onnx/resolve/main/tokens.txt",
        bytes: 67_605,
        sha256: "ee60967630213f31951817ac8b402b92ec18cce80718a24a49b388e56672dfb2",
    },
];

/// AI4Bharat IndicConformer (Bengali, int8 NeMo CTC via `parismitaglobalsolutions`, Apache 2.0 / MIT).
pub const BANGLA_STT: Pack = Pack {
    name: "indicconformer-bn-int8",
    url: "https://huggingface.co/parismitaglobalsolutions/indicconformer-sherpa-onnx/resolve/main/bn/model.int8.onnx",
    bytes: 197_663_183,
    sha256: "",
    files: &["model.int8.onnx", "tokens.txt"],
    spec: BANGLA_STT_FILES,
};

const BANGLA_VOICE_FILES: &[FileSpec] = &[
    FileSpec {
        path: "config.json",
        url: "https://huggingface.co/sulabhkatiyar/indic-tiny-tts-bengali/resolve/main/config.json",
        bytes: 3_210,
        sha256: "d1fb3a15c2a5d6c10de5111934bfada8c2c3cba18ca64bae7e07d18b200e4ee9",
    },
    FileSpec {
        path: "onnx/onnx_manifest.json",
        url: "https://huggingface.co/sulabhkatiyar/indic-tiny-tts-bengali/resolve/main/onnx/onnx_manifest.json",
        bytes: 3_119,
        sha256: "04f76087b28a5d57a8d98d4b5981129669e48a0f401dcea48a229a6080a048a8",
    },
    FileSpec {
        path: "onnx/text_encoder.onnx",
        url: "https://huggingface.co/sulabhkatiyar/indic-tiny-tts-bengali/resolve/main/onnx/text_encoder.onnx",
        bytes: 17_692_254,
        sha256: "d045dfbf357db187f92cb8c231610f0d5e04134f3a5202dfc540e093405f20f6",
    },
    FileSpec {
        path: "onnx/flow_decoder.onnx",
        url: "https://huggingface.co/sulabhkatiyar/indic-tiny-tts-bengali/resolve/main/onnx/flow_decoder.onnx",
        bytes: 19_169_253,
        sha256: "1e29b324d5ee35945b22932184f8e44ab4de8bd656e2528749602ac071e505cf",
    },
    FileSpec {
        path: "onnx/vocoder.onnx",
        url: "https://huggingface.co/sulabhkatiyar/indic-tiny-tts-bengali/resolve/main/onnx/vocoder.onnx",
        bytes: 54_150_036,
        sha256: "44d36238a761750447038895ab194e2378f6f4ba2c2d089a4766fa52810ef353",
    },
    FileSpec {
        path: "bn.tsv.gz",
        url: "https://huggingface.co/sulabhkatiyar/indic-tiny-tts-bengali/resolve/main/indic_tiny_tts/textnorm/_translit/lexicon/bn.tsv.gz",
        bytes: 137_172,
        sha256: "02a62002750c4da87cc81fda9e57efb49eb9b7b33c76f6d751ec32f47e00f811",
    },
];

/// Indic Tiny TTS Bengali (CC-BY-4.0, 24 kHz, female + male, built-in English->Bengali lexicon).
pub const BANGLA_VOICE: Pack = Pack {
    name: "indic-tiny-tts-bengali",
    url: "https://huggingface.co/sulabhkatiyar/indic-tiny-tts-bengali/resolve/main/onnx/vocoder.onnx",
    bytes: 91_155_044,
    sha256: "",
    files: &[
        "config.json",
        "onnx/onnx_manifest.json",
        "onnx/text_encoder.onnx",
        "onnx/flow_decoder.onnx",
        "onnx/vocoder.onnx",
        "bn.tsv.gz",
    ],
    spec: BANGLA_VOICE_FILES,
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
    spec: &[],
};

pub const NAME: &str = PARAKEET.name;
pub const URL: &str = PARAKEET.url;
pub const BYTES: u64 = PARAKEET.bytes;
pub const FILES: &[&str] = PARAKEET.files;

/// The speech to text model the settings pick: `parakeet` (the default) or `bangla` (`omni`).
pub fn active() -> &'static Pack {
    let s = wingmode_config::Settings::load();
    match s.voice_model.trim().to_ascii_lowercase().as_str() {
        "bangla" | "omni" => &BANGLA_STT,
        _ => &PARAKEET,
    }
}

/// `<data dir>/models`.
pub fn models_dir() -> Option<PathBuf> {
    wingmode_config::paths::data_dir().map(|d| d.join("models"))
}

/// Where the active speech model is (or would be) installed.
pub fn dir() -> Option<PathBuf> {
    pack_dir(active())
}

/// The active speech model's directory, if every file the recognizer needs is there.
pub fn installed() -> Option<PathBuf> {
    pack_installed(active())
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

/// Download and unpack the active speech model. See [`install_pack`].
pub fn install(progress: impl FnMut(u64, u64), cancel: &AtomicBool) -> Result<PathBuf> {
    install_pack(active(), progress, cancel)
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
    if !pack.spec.is_empty() {
        return install_files(pack, &models, progress, cancel);
    }
    install_from(
        |from| fetch(pack.url, from),
        pack,
        &models,
        progress,
        cancel,
    )
}

fn install_files(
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
    let mut base_done = 0u64;
    let total = pack.bytes.max(1);
    let result = (|| {
        for spec in pack.spec {
            let dest = partial.join(spec.path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| err(format!("Could not create {}: {e}", parent.display())))?;
            }
            for attempt in 0..2 {
                let restart = AtomicBool::new(false);
                let res = (|| {
                    let mut file_progress = |d: u64, _| {
                        progress(base_done + d, total);
                    };
                    let mut download = Download {
                        open: |from| fetch(spec.url, from),
                        body: None,
                        hash: Sha256::new(),
                        done: 0,
                        total: spec.bytes,
                        retries: RETRIES,
                        progress: &mut file_progress,
                        cancel,
                        range_rejected: &restart,
                    };
                    let mut out = fs::File::create(&dest)
                        .map_err(|e| err(format!("Could not create {}: {e}", dest.display())))?;
                    io::copy(&mut download, &mut out).map_err(|e| failed(&e, cancel))?;
                    if hex(&download.hash.finalize()) != spec.sha256 {
                        return Err(err(
                            "The download is not the file Wingmode expects, so it was thrown away. Try again; \
                             if it keeps happening, update Wingmode.",
                        ));
                    }
                    Ok(())
                })();
                if let Err(e) = res {
                    if !restart.load(Ordering::Relaxed)
                        || cancel.load(Ordering::Relaxed)
                        || attempt == 1
                    {
                        return Err(e);
                    }
                } else {
                    break;
                }
            }
            base_done += spec.bytes;
        }
        if !complete(&partial, pack.files) {
            return Err(err("The download is missing model files."));
        }
        let _ = fs::remove_dir_all(&target);
        fs::rename(&partial, &target)
            .map_err(|e| err(format!("Could not move the model into place: {e}")))?;
        Ok(target.clone())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&partial);
    }
    result
}

fn install_from(
    mut open: impl FnMut(u64) -> io::Result<Box<dyn Read>>,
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

    for attempt in 0..2 {
        let _ = fs::remove_dir_all(&partial);
        let restart = AtomicBool::new(false);
        let result = (|| {
            let download = Download {
                open: &mut open,
                body: None,
                hash: Sha256::new(),
                done: 0,
                total: pack.bytes,
                retries: RETRIES,
                progress: &mut progress,
                cancel,
                range_rejected: &restart,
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
        if result.is_ok()
            || !restart.load(Ordering::Relaxed)
            || cancel.load(Ordering::Relaxed)
            || attempt == 1
        {
            return result;
        }
        tracing::warn!("download range rejected; restarting from byte 0");
    }
    unreachable!()
}

fn is_range_error(e: &io::Error) -> bool {
    e.to_string().contains("range not satisfiable")
}

/// Remove the installed active speech model.
pub fn uninstall() -> Result<()> {
    uninstall_pack(active())
}

pub fn uninstall_pack(pack: &Pack) -> Result<()> {
    match pack_dir(pack) {
        Some(d) if d.exists() => fs::remove_dir_all(&d)
            .map_err(|e| err(format!("Could not remove {}: {e}", d.display()))),
        _ => Ok(()),
    }
}

fn failed(e: &io::Error, cancel: &AtomicBool) -> crate::VoiceError {
    if cancel.load(Ordering::Relaxed) {
        err("Download cancelled.")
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
    let resp = req.call().map_err(|e| {
        if from > 0 && matches!(e, ureq::Error::StatusCode(416)) {
            io::Error::new(io::ErrorKind::InvalidData, "range not satisfiable")
        } else {
            io::Error::other(e)
        }
    })?;
    if from > 0 && resp.status() != 206 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "range not satisfiable",
        ));
    }
    let body = resp.into_body().into_with_config().limit(u64::MAX);
    Ok(Box::new(body.reader()))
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
    range_rejected: &'a AtomicBool,
}

impl<O, F> Download<'_, O, F>
where
    O: FnMut(u64) -> io::Result<Box<dyn Read>>,
{
    fn try_read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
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
                Err(e) if is_range_error(&e) => {
                    self.range_rejected.store(true, Ordering::Relaxed);
                    return Err(e);
                }
                Err(e) if self.retries == 0 => return Err(e),
                Err(e) => {
                    tracing::warn!("download broke at {} bytes: {e}", self.done);
                    self.body = None;
                    let tried = RETRIES - self.retries;
                    self.retries -= 1;
                    std::thread::sleep(WAIT * 2u32.pow(tried));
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
        range_rejected: &'a AtomicBool,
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
            range_rejected,
        }
    }

    #[test]
    fn a_broken_download_goes_on_where_it_stopped() {
        let data: Vec<u8> = (0..10_000u32).map(|i| i as u8).collect();
        let cancel = AtomicBool::new(false);
        let range_rejected = AtomicBool::new(false);
        let mut seen = 0;
        let mut progress = |d: u64, t: u64| {
            assert_eq!(t, 10_000);
            seen = d;
        };
        let mut r = download(
            flaky(&data, 3_000),
            10_000,
            &mut progress,
            &cancel,
            &range_rejected,
        );
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, data);
        assert_eq!(hex(&r.hash.finalize()), hex(&Sha256::digest(&data)));
        assert_eq!(seen, 10_000);
    }

    #[test]
    fn a_dead_server_is_given_up_on() {
        let cancel = AtomicBool::new(false);
        let range_rejected = AtomicBool::new(false);
        let mut noop = |_: u64, _: u64| {};
        let mut calls = 0;
        let open = |_| {
            calls += 1;
            Err(io::Error::other("no route"))
        };
        let mut r = download(open, 10, &mut noop, &cancel, &range_rejected);
        assert_eq!(r.read(&mut [0; 4]).unwrap_err().to_string(), "no route");
        assert_eq!(calls, RETRIES + 1);
    }

    #[test]
    fn cancelling_ends_a_copy() {
        let data = vec![7u8; 10_000];
        let cancel = AtomicBool::new(true);
        let range_rejected = AtomicBool::new(false);
        let mut noop = |_: u64, _: u64| {};
        let mut r = download(
            flaky(&data, 10_000),
            10_000,
            &mut noop,
            &cancel,
            &range_rejected,
        );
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
            spec: &[],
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

        // A 416 on resume restarts cleanly from byte 0 instead of retrying forever.
        let mut rejected_once = false;
        let mut saw_restart = false;
        let mut calls = 0u32;
        let flaky_416 = |from: u64| -> io::Result<Box<dyn Read>> {
            calls += 1;
            if from > 0 && !rejected_once {
                rejected_once = true;
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "range not satisfiable",
                ));
            }
            if rejected_once && from == 0 {
                saw_restart = true;
            }
            let end = if !rejected_once {
                40.min(data.len())
            } else {
                data.len()
            };
            Ok(Box::new(io::Cursor::new(data[from as usize..end].to_vec())))
        };
        let dir = install_from(flaky_416, &pack, &models, |_, _| {}, &cancel).unwrap();
        assert!(rejected_once && saw_restart, "calls={calls}");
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
        assert!(!complete(&tmp, BANGLA_VOICE.files));
        for f in BANGLA_VOICE.files {
            let p = tmp.join(f);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(p, b"x").unwrap();
        }
        assert!(complete(&tmp, BANGLA_VOICE.files));
        fs::remove_dir_all(&tmp).unwrap();
    }
}
