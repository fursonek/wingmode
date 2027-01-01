//! API keys in the OS credential store, one entry per provider: `wingmode:<provider>`.

use wingmode_core::{Error, Result};

/// A provider's stored key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Secret {
    Claude,
    OpenAi,
    Gemini,
    OpenRouter,
    /// A local or self-hosted OpenAI-compatible server (Ollama, LM Studio, vLLM).
    Local,
}

/// Trims whitespace and leading/trailing invisible format characters (such as a UTF-8 BOM from
/// piped PowerShell input) off an API key.
pub fn clean_key(value: &str) -> &str {
    value.trim_matches(|c: char| c.is_whitespace() || wingmode_core::is_hidden_format_char(c))
}

/// Cleans and checks an API key before it is stored or sent in an HTTP header.
pub fn validate_key(value: &str) -> Result<&str> {
    let value = clean_key(value);
    if value.is_empty() {
        return Err(Error::Other("the key is empty".into()));
    }
    if value.chars().any(char::is_control) {
        return Err(Error::Other("the key contains control characters".into()));
    }
    if !value.chars().all(|c| c.is_ascii_graphic()) {
        return Err(Error::Other(
            "the key contains spaces or non-ASCII characters".into(),
        ));
    }
    Ok(value)
}

impl Secret {
    pub const ALL: [Secret; 5] = [
        Secret::Claude,
        Secret::OpenAi,
        Secret::Gemini,
        Secret::OpenRouter,
        Secret::Local,
    ];

    pub fn from_word(word: &str) -> Option<Self> {
        match word.to_ascii_lowercase().as_str() {
            "claude" | "anthropic" => Some(Self::Claude),
            "openai" | "openai-compat" => Some(Self::OpenAi),
            "gemini" | "google" => Some(Self::Gemini),
            "openrouter" => Some(Self::OpenRouter),
            "local" | "ollama" => Some(Self::Local),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::OpenAi => "openai",
            Self::Gemini => "gemini",
            Self::OpenRouter => "openrouter",
            Self::Local => "local",
        }
    }

    fn target(self) -> String {
        format!("wingmode:{}", self.name())
    }

    /// The stored key, if there is one. Trims any stray whitespace or BOM from earlier saves.
    pub fn get(self) -> Result<Option<String>> {
        Ok(imp::read(&self.target())?
            .map(|k| clean_key(&k).to_string())
            .filter(|k| !k.is_empty()))
    }

    /// Stores the key, replacing any earlier one.
    pub fn set(self, value: &str) -> Result<()> {
        let value = validate_key(value)?;
        imp::write(&self.target(), value)
    }

    /// Removes the key. Returns whether one was stored.
    pub fn delete(self) -> Result<bool> {
        imp::delete(&self.target())
    }
}

/// Shows only the start and the last four characters of a key.
pub fn mask(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() <= 12 {
        return "•".repeat(chars.len());
    }
    let head: String = chars[..7].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}…{tail}")
}

/// Reads one line from standard input. When it is a console, typing is not echoed.
pub fn read_hidden_line() -> Result<String> {
    let _guard = imp::EchoOff::new();
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| Error::Other(format!("reading the key: {e}")))?;
    Ok(clean_key(&line).to_string())
}

#[cfg(windows)]
mod imp {
    use windows::Win32::Foundation::{ERROR_NOT_FOUND, HANDLE};
    use windows::Win32::Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
        CredReadW, CredWriteW,
    };
    use windows::Win32::System::Console::{
        CONSOLE_MODE, ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE,
        SetConsoleMode,
    };
    use windows::core::{HSTRING, PWSTR};
    use wingmode_core::{Error, Result};

    fn err(what: &str, e: windows::core::Error) -> Error {
        Error::Other(format!("Credential Manager: {what}: {e}"))
    }

    pub fn read(target: &str) -> Result<Option<String>> {
        let name = HSTRING::from(target);
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        // SAFETY: `name` outlives the call; on success `cred` points at a CREDENTIALW that we
        // read once and free with CredFree.
        unsafe {
            match CredReadW(&name, CRED_TYPE_GENERIC, None, &mut cred) {
                Ok(()) => {}
                Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(None),
                Err(e) => return Err(err("read", e)),
            }
            let c = &*cred;
            if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                CredFree(cred.cast());
                return Ok(None);
            }
            let bytes = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
            let value = String::from_utf8(bytes.to_vec());
            CredFree(cred.cast());
            value
                .map(Some)
                .map_err(|_| Error::Other("Credential Manager: stored key is not UTF-8".into()))
        }
    }

    pub fn write(target: &str, value: &str) -> Result<()> {
        let mut name: Vec<u16> = target.encode_utf16().chain(Some(0)).collect();
        let mut user: Vec<u16> = "wingmode".encode_utf16().chain(Some(0)).collect();
        let mut blob = value.as_bytes().to_vec();
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(name.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            ..Default::default()
        };
        // SAFETY: every pointer in `cred` points into a local buffer that outlives the call.
        let res = unsafe { CredWriteW(&cred, 0) };
        blob.fill(0);
        res.map_err(|e| err("write", e))
    }

    pub fn delete(target: &str) -> Result<bool> {
        let name = HSTRING::from(target);
        // SAFETY: `name` outlives the call.
        match unsafe { CredDeleteW(&name, CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(true),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(false),
            Err(e) => Err(err("delete", e)),
        }
    }

    /// Turns console echo off while alive. Does nothing when stdin is not a console.
    pub struct EchoOff(Option<(HANDLE, CONSOLE_MODE)>);

    impl EchoOff {
        pub fn new() -> Self {
            // SAFETY: console mode calls on the process's own stdin handle.
            unsafe {
                let Ok(h) = GetStdHandle(STD_INPUT_HANDLE) else {
                    return Self(None);
                };
                let mut mode = CONSOLE_MODE::default();
                if GetConsoleMode(h, &mut mode).is_err() {
                    return Self(None);
                }
                if SetConsoleMode(h, mode & !ENABLE_ECHO_INPUT).is_err() {
                    return Self(None);
                }
                Self(Some((h, mode)))
            }
        }
    }

    impl Drop for EchoOff {
        fn drop(&mut self) {
            if let Some((h, mode)) = self.0 {
                // SAFETY: restores the mode read in `new` on the same handle.
                let _ = unsafe { SetConsoleMode(h, mode) };
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use wingmode_core::{Error, Result};

    pub fn read(_: &str) -> Result<Option<String>> {
        Ok(None)
    }
    pub fn write(_: &str, _: &str) -> Result<()> {
        Err(Error::Unsupported(
            "storing keys arrives with the macOS and Linux ports",
        ))
    }
    pub fn delete(_: &str) -> Result<bool> {
        Ok(false)
    }
    pub struct EchoOff;
    impl EchoOff {
        pub fn new() -> Self {
            Self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_keys() {
        assert_eq!(mask("sk-ant-api03-abcdefghijklmnop"), "sk-ant-…mnop");
        assert_eq!(mask("short"), "•••••");
    }

    #[test]
    fn words() {
        assert_eq!(Secret::from_word("Anthropic"), Some(Secret::Claude));
        assert_eq!(Secret::from_word("gemini"), Some(Secret::Gemini));
        assert_eq!(Secret::from_word("ollama"), Some(Secret::Local));
        assert_eq!(Secret::from_word("mistral"), None);
    }

    #[test]
    fn cleans_bom_and_edge_whitespace() {
        assert_eq!(
            clean_key("\u{FEFF}AQ.Ab8RN6testV5sA\r\n"),
            "AQ.Ab8RN6testV5sA"
        );
        assert_eq!(
            clean_key("  \u{FEFF}\u{200B}sk-ant-123\u{FEFF} \n"),
            "sk-ant-123"
        );
        assert_eq!(clean_key("\u{FEFF}   \r\n"), "");
    }

    #[test]
    fn validates_keys() {
        assert_eq!(
            validate_key("\u{FEFF}AQ.Ab8RN6-test_V5sA\n").unwrap(),
            "AQ.Ab8RN6-test_V5sA"
        );
        assert!(validate_key(" \u{FEFF} ").is_err());
        assert!(validate_key("sk-abc\ndef").is_err());
        assert!(validate_key("sk-abc def").is_err());
        assert!(validate_key("sk-abc\u{FEFF}def").is_err());
        assert!(validate_key("sk-abc\u{200B}def").is_err());
        assert!(validate_key("sk-abc—def").is_err());
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "writes to the real Credential Manager"]
    fn round_trip() {
        let t = "wingmode:test-round-trip";
        imp::write(t, "value-123").unwrap();
        assert_eq!(imp::read(t).unwrap().as_deref(), Some("value-123"));
        assert!(imp::delete(t).unwrap());
        assert_eq!(imp::read(t).unwrap(), None);
        assert!(!imp::delete(t).unwrap());
    }
}
