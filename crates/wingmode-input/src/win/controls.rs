//! One Wingmode at the controls at a time, whichever program it runs in.

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::core::{PCWSTR, w};
use wingmode_core::{Error, Result};

/// The mouse and keyboard, held for one live flight. The app, the command line and the MCP
/// server each take it before they act, so two of them never pull the pointer in two
/// directions. It belongs to the thread that took it.
pub struct Controls(HANDLE);

impl Controls {
    /// Takes the controls, or says that another Wingmode has them.
    pub fn take() -> Result<Self> {
        Self::named(w!("Local\\Wingmode.Controls"))
    }

    fn named(name: PCWSTR) -> Result<Self> {
        // SAFETY: a named mutex; the handle is closed in `drop` or right here.
        unsafe {
            let h = CreateMutexW(None, false, name)
                .map_err(|e| Error::Input(format!("the controls lock: {e}")))?;
            match WaitForSingleObject(h, 0) {
                // Abandoned: the Wingmode that had it crashed.
                WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(h)),
                _ => {
                    let _ = CloseHandle(h);
                    Err(Error::Other(
                        "Another Wingmode is flying right now. Wait until it ends, or press Esc twice to stop it.".into(),
                    ))
                }
            }
        }
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        // SAFETY: this thread owns the mutex, since `Controls` cannot leave it.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_at_a_time() {
        const NAME: PCWSTR = w!("Local\\Wingmode.Controls.Test");
        let first = Controls::named(NAME).unwrap();
        // A mutex lets its own thread in again, so ask from another one.
        let second = || std::thread::spawn(|| Controls::named(NAME).is_ok()).join();
        assert!(!second().unwrap());
        drop(first);
        assert!(second().unwrap());
    }
}
