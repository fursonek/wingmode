//! Windows input through `SendInput`. Every event carries [`crate::INJECTED_TAG`].

mod clipboard;
mod controls;
pub mod hooks;
pub mod launch;

use std::sync::Once;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW,
    SendInput, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1,
    VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, VkKeyScanW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetCursorPos, GetSystemMetrics, GetWindowTextW, IsIconic,
    IsWindowVisible, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::BOOL;
use wingmode_core::{
    Chord, Error, Injector, Key, Modifier, Motion, MouseButton, Point, Rect, Result,
};

use crate::INJECTED_TAG;
use crate::coords::to_normalized;
pub use controls::Controls;

/// The virtual desktop in physical pixels (all monitors).
pub fn virtual_desktop() -> Rect {
    // SAFETY: GetSystemMetrics has no preconditions.
    unsafe {
        Rect::new(
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

pub fn cursor_pos() -> Option<Point> {
    let mut p = POINT::default();
    // SAFETY: `p` is a local out value.
    unsafe { GetCursorPos(&mut p) }
        .ok()
        .map(|_| Point::new(p.x, p.y))
}

/// True while Esc is physically or virtually held down.
pub fn escape_down() -> bool {
    // SAFETY: GetAsyncKeyState has no preconditions.
    (unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16 & 0x8000) != 0
}

fn mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED_TAG,
            },
        },
    }
}

fn keyboard(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INJECTED_TAG,
            },
        },
    }
}

/// A virtual key no app listens to (0xE8 is unassigned), for taps that must not do anything.
pub const VK_UNASSIGNED: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// Time between typed characters.
const CHAR_PAUSE: Duration = Duration::from_millis(10);

fn send(inputs: &[INPUT]) -> Result<()> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` is a valid slice of initialised INPUT structures.
    let sent = unsafe { SendInput(inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        return Err(Error::Input(format!(
            "SendInput delivered {sent} of {} events. Windows blocks input to windows of \
             apps running as administrator; Wingmode does not run elevated.",
            inputs.len()
        )));
    }
    Ok(())
}

/// Keys that need the extended-key flag so apps see the navigation key, not the keypad one.
fn is_extended(vk: VIRTUAL_KEY) -> bool {
    [
        VK_DELETE, VK_INSERT, VK_HOME, VK_END, VK_PRIOR, VK_NEXT, VK_UP, VK_DOWN, VK_LEFT,
        VK_RIGHT, VK_LWIN,
    ]
    .contains(&vk)
}

fn key_event(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    // SAFETY: MapVirtualKeyW has no preconditions.
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    if is_extended(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    keyboard(vk, scan, flags)
}

fn modifier_vk(m: Modifier) -> VIRTUAL_KEY {
    match m {
        Modifier::Ctrl => VK_CONTROL,
        Modifier::Alt => VK_MENU,
        Modifier::Shift => VK_SHIFT,
        Modifier::Win => VK_LWIN,
    }
}

/// The virtual key for `key`, plus any modifiers the layout needs to produce it.
fn key_vk(key: Key) -> Result<(VIRTUAL_KEY, Vec<Modifier>)> {
    let vk = match key {
        Key::Enter => VK_RETURN,
        Key::Tab => VK_TAB,
        Key::Esc => VK_ESCAPE,
        Key::Backspace => VK_BACK,
        Key::Delete => VK_DELETE,
        Key::Insert => VK_INSERT,
        Key::Home => VK_HOME,
        Key::End => VK_END,
        Key::PageUp => VK_PRIOR,
        Key::PageDown => VK_NEXT,
        Key::Up => VK_UP,
        Key::Down => VK_DOWN,
        Key::Left => VK_LEFT,
        Key::Right => VK_RIGHT,
        Key::Space => VK_SPACE,
        Key::Win => VK_LWIN,
        Key::F(n) => VIRTUAL_KEY(VK_F1.0 + (n as u16 - 1)),
        Key::Char(c) if c.is_ascii_lowercase() => VIRTUAL_KEY(c.to_ascii_uppercase() as u16),
        Key::Char(c) if c.is_ascii_digit() => VIRTUAL_KEY(c as u16),
        Key::Char(c) => {
            // SAFETY: VkKeyScanW has no preconditions.
            let r = unsafe { VkKeyScanW(c as u16) };
            if r == -1 {
                return Err(Error::Input(format!(
                    "the keyboard layout has no key for '{c}'"
                )));
            }
            let mut extra = Vec::new();
            let shift_state = (r as u16 >> 8) & 0xff;
            if shift_state & 1 != 0 {
                extra.push(Modifier::Shift);
            }
            if shift_state & 2 != 0 {
                extra.push(Modifier::Ctrl);
            }
            if shift_state & 4 != 0 {
                extra.push(Modifier::Alt);
            }
            return Ok((VIRTUAL_KEY(r as u16 & 0xff), extra));
        }
    };
    Ok((vk, Vec::new()))
}

/// `SendInput`-based injector. Tracks what it holds so `release_all` can let go.
#[derive(Default)]
pub struct SendInputInjector {
    held_keys: Vec<VIRTUAL_KEY>,
    held_buttons: Vec<MouseButton>,
}

/// The buttons Wingmode holds down in the middle of a drag, one bit each, for [`let_go`].
static HELD_BUTTONS: AtomicU8 = AtomicU8::new(0);

const BUTTONS: [MouseButton; 3] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];

fn button_bit(b: MouseButton) -> u8 {
    match b {
        MouseButton::Left => 1,
        MouseButton::Right => 2,
        MouseButton::Middle => 4,
    }
}

/// Lets go of every button. Release builds end at a panic without unwinding, and a button
/// left down would keep dragging whatever is under the person's pointer.
fn let_go() {
    let held = HELD_BUTTONS.swap(0, Ordering::SeqCst);
    let ups: Vec<INPUT> = BUTTONS
        .into_iter()
        .filter(|b| held & button_bit(*b) != 0)
        .map(|b| mouse(0, 0, 0, button_flags(b).1))
        .collect();
    let _ = send(&ups);
}

impl SendInputInjector {
    pub fn new() -> Self {
        static AT_PANIC: Once = Once::new();
        AT_PANIC.call_once(|| {
            let before = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                let_go();
                before(info);
            }));
        });
        Self::default()
    }

    fn move_to(&self, p: Point) -> Result<()> {
        let (nx, ny) = to_normalized(virtual_desktop(), p);
        send(&[mouse(
            nx,
            ny,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        )])
    }
}

/// Fails once the person has used the mouse or the keyboard or taken the controls, so a long
/// glide or a long text stops early.
fn stop_if_taken() -> Result<()> {
    if hooks::interrupted() {
        return Err(Error::Input("you used the mouse or keyboard".into()));
    }
    Ok(())
}

fn button_flags(b: MouseButton) -> (MOUSE_EVENT_FLAGS, MOUSE_EVENT_FLAGS) {
    match b {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    }
}

impl Injector for SendInputInjector {
    fn pointer_move(&mut self, to: Point, motion: Motion) -> Result<()> {
        match motion {
            Motion::Instant => self.move_to(to),
            Motion::Glide { ms } => {
                let from = cursor_pos().unwrap_or(to);
                let steps = (ms / 8).max(1);
                for i in 1..=steps {
                    let t = i as f64 / steps as f64;
                    // Ease out: fast start, gentle landing the eye can follow.
                    let e = 1.0 - (1.0 - t).powi(3);
                    let p = Point::new(
                        from.x + ((to.x - from.x) as f64 * e).round() as i32,
                        from.y + ((to.y - from.y) as f64 * e).round() as i32,
                    );
                    stop_if_taken()?;
                    self.move_to(p)?;
                    if i < steps {
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
                Ok(())
            }
        }
    }

    fn button(&mut self, button: MouseButton, down: bool) -> Result<()> {
        let (d, u) = button_flags(button);
        send(&[mouse(0, 0, 0, if down { d } else { u })])?;
        if down {
            HELD_BUTTONS.fetch_or(button_bit(button), Ordering::SeqCst);
            self.held_buttons.push(button);
        } else {
            HELD_BUTTONS.fetch_and(!button_bit(button), Ordering::SeqCst);
            self.held_buttons.retain(|b| *b != button);
        }
        Ok(())
    }

    fn click(&mut self, button: MouseButton, count: u8) -> Result<()> {
        let (d, u) = button_flags(button);
        for i in 0..count.max(1) {
            send(&[mouse(0, 0, 0, d), mouse(0, 0, 0, u)])?;
            if i + 1 < count {
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        Ok(())
    }

    fn scroll(&mut self, dx: i32, dy: i32) -> Result<()> {
        let mut events = Vec::new();
        if dy != 0 {
            events.push(mouse(
                0,
                0,
                dy.saturating_mul(120) as u32,
                MOUSEEVENTF_WHEEL,
            ));
        }
        if dx != 0 {
            events.push(mouse(
                0,
                0,
                dx.saturating_mul(120) as u32,
                MOUSEEVENTF_HWHEEL,
            ));
        }
        send(&events)
    }

    fn key(&mut self, chord: &Chord) -> Result<()> {
        let (vk, extra) = key_vk(chord.key)?;
        let mut mods: Vec<Modifier> = chord.mods.iter().copied().chain(extra).collect();
        mods.sort();
        mods.dedup();
        let mod_vks: Vec<VIRTUAL_KEY> = mods.into_iter().map(modifier_vk).collect();
        let mut events = Vec::with_capacity(mod_vks.len() * 2 + 2);
        events.extend(mod_vks.iter().map(|&m| key_event(m, false)));
        events.push(key_event(vk, false));
        events.push(key_event(vk, true));
        events.extend(mod_vks.iter().rev().map(|&m| key_event(m, true)));
        self.held_keys.extend(&mod_vks);
        let r = send(&events);
        if r.is_ok() {
            self.held_keys.clear();
        }
        r
    }

    fn type_text(&mut self, text: &str) -> Result<()> {
        // One character per SendInput, paced. Bursts of key events confuse apps that read
        // input asynchronously (the Windows 11 Notepad drops and repeats characters when 24
        // arrive at once), so this types at about 100 characters a second, like a fast typist.
        for c in text.chars() {
            stop_if_taken()?;
            let mut events = Vec::with_capacity(4);
            let pause = match c {
                '\r' => continue,
                '\n' => {
                    events.push(key_event(VK_RETURN, false));
                    events.push(key_event(VK_RETURN, true));
                    CHAR_PAUSE * 3
                }
                '\t' => {
                    events.push(key_event(VK_TAB, false));
                    events.push(key_event(VK_TAB, true));
                    CHAR_PAUSE * 2
                }
                c => {
                    let mut units = [0u16; 2];
                    let units = c.encode_utf16(&mut units);
                    for &u in units.iter() {
                        events.push(keyboard(VIRTUAL_KEY(0), u, KEYEVENTF_UNICODE));
                    }
                    for &u in units.iter() {
                        events.push(keyboard(
                            VIRTUAL_KEY(0),
                            u,
                            KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        ));
                    }
                    CHAR_PAUSE
                }
            };
            send(&events)?;
            std::thread::sleep(pause);
        }
        Ok(())
    }

    fn focus_window(&mut self, query: &str) -> Result<Option<String>> {
        use windows::Win32::System::Threading::GetCurrentProcessId;
        use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

        let needle = wingmode_core::strip_format_chars(query);
        let needle = needle.trim().to_lowercase();
        if needle.is_empty() {
            return Ok(None);
        }
        struct Search {
            needle: String,
            own_pid: u32,
            found: Option<(HWND, String)>,
            elsewhere: Option<(HWND, String)>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
            // SAFETY: `lparam` is the `&mut Search` passed to EnumWindows below, alive for
            // the whole enumeration.
            let search = unsafe { &mut *(lparam.0 as *mut Search) };
            // SAFETY: `hwnd` comes from EnumWindows; the buffer is a local.
            unsafe {
                if !IsWindowVisible(hwnd).as_bool() {
                    return BOOL(1);
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid == search.own_pid {
                    return BOOL(1);
                }
                let mut buf = [0u16; 512];
                let n = GetWindowTextW(hwnd, &mut buf);
                if n <= 0 {
                    return BOOL(1);
                }
                // Edge writes "Microsoft Edge" with an invisible character in it, which nobody
                // who asks for the window knows.
                let title = String::from_utf16_lossy(&buf[..n as usize]);
                let title = wingmode_core::strip_format_chars(&title);
                if !title.to_lowercase().contains(&search.needle) || process_name(pid) == OWN_APP {
                    return BOOL(1);
                }
                // One on another desktop will do when there is none on this one.
                if cloaked(hwnd) {
                    search.elsewhere.get_or_insert((hwnd, title));
                } else {
                    search.found = Some((hwnd, title));
                    return BOOL(0);
                }
            }
            BOOL(1)
        }
        // SAFETY: returns the calling process's id.
        let own_pid = unsafe { GetCurrentProcessId() };
        let mut search = Search {
            needle,
            own_pid,
            found: None,
            elsewhere: None,
        };
        // SAFETY: the callback only dereferences `lparam` as the `Search` we pass, which
        // outlives the call. EnumWindows reports an error when the callback stops early.
        let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)) };
        let Some((hwnd, title)) = search.found.or(search.elsewhere) else {
            return Ok(None);
        };
        // A tagged tap makes this process the last to receive input, which Windows requires
        // before it lets SetForegroundWindow succeed. Not Alt: a lone Alt tap puts the window
        // in front into menu mode, and the next letters typed become menu commands.
        send(&[
            key_event(VK_UNASSIGNED, false),
            key_event(VK_UNASSIGNED, true),
        ])?;
        // SAFETY: `hwnd` was a valid top-level window moments ago; both calls tolerate a
        // window that has since closed.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if !SetForegroundWindow(hwnd).as_bool() {
                tracing::warn!(%title, "SetForegroundWindow refused");
            }
        }
        Ok(Some(title))
    }

    fn paste_text(&mut self, text: &str) -> Result<bool> {
        stop_if_taken()?;
        let Some(paste) = clipboard::Paste::prepare(text) else {
            return Ok(false);
        };
        let sent = self.key(&Chord::new(vec![Modifier::Ctrl], Key::Char('v')));
        paste.finish();
        sent.map(|()| true)
    }

    fn open(&mut self, what: &str) -> Result<Option<String>> {
        stop_if_taken()?;
        // As in `focus_window`: the last process to receive input may hand the front to the
        // app it starts.
        send(&[
            key_event(VK_UNASSIGNED, false),
            key_event(VK_UNASSIGNED, true),
        ])?;
        launch::open(what)
    }

    fn release_all(&mut self) -> Result<()> {
        let mut events: Vec<INPUT> = self
            .held_keys
            .drain(..)
            .map(|vk| key_event(vk, true))
            .collect();
        for b in self.held_buttons.drain(..) {
            HELD_BUTTONS.fetch_and(!button_bit(b), Ordering::SeqCst);
            events.push(mouse(0, 0, 0, button_flags(b).1));
        }
        send(&events)
    }

    fn foreground(&mut self) -> Option<wingmode_core::Foreground> {
        foreground()
    }
}

impl Drop for SendInputInjector {
    fn drop(&mut self) {
        let _ = self.release_all();
    }
}

/// The foreground window's executable name (lowercase) and title.
pub fn foreground() -> Option<wingmode_core::Foreground> {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    // SAFETY: read-only queries on the foreground window; the buffer is a local.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        let title = String::from_utf16_lossy(&buf[..n]);
        let title = wingmode_core::strip_format_chars(&title).trim().to_string();
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, &mut class).max(0) as usize;
        Some(wingmode_core::Foreground {
            app: process_name(pid),
            title,
            elevated: runs_above_us(pid),
            console: String::from_utf16_lossy(&class[..n]) == "ConsoleWindowClass",
            handle: hwnd.0 as isize,
        })
    }
}

/// Hidden by Windows although it counts as visible: a store app that is asleep, or a window on
/// another virtual desktop.
fn cloaked(hwnd: HWND) -> bool {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};

    let mut cloaked = 0u32;
    // SAFETY: a read-only query into a local.
    let asked = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        )
    };
    asked.is_ok() && cloaked != 0
}

/// The desktop app: a flight, also one from the command line, never works in its window.
const OWN_APP: &str = "wingmode-app.exe";

/// The executable of process `pid`, lowercase. Empty when Windows does not say.
fn process_name(pid: u32) -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: opens the process for a name query only and closes the handle; the buffer is a
    // local and `len` its size.
    let named = unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let r =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.is_ok()
    };
    if !named {
        return String::new();
    }
    String::from_utf16_lossy(&path[..len as usize])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .to_lowercase()
}

/// Whether process `pid` runs as administrator while this one does not. Windows drops input
/// sent from a normal process to such a window without an error.
fn runs_above_us(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    /// `None` when Windows does not let us ask.
    unsafe fn elevated(process: HANDLE) -> Option<bool> {
        let mut token = HANDLE::default();
        let mut info = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        // SAFETY: `process` is a live handle with query rights; outputs are locals of the size
        // given, and the token is closed here.
        unsafe {
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let r = GetTokenInformation(
                token,
                TokenElevation,
                Some(&mut info as *mut TOKEN_ELEVATION as *mut _),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut len,
            );
            let _ = CloseHandle(token);
            r.ok()?;
        }
        Some(info.TokenIsElevated != 0)
    }
    // SAFETY: queries on our own process and on `pid`, whose handle is closed here.
    unsafe {
        if elevated(GetCurrentProcess()) == Some(true) {
            return false;
        }
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let above = elevated(h).unwrap_or(true);
        let _ = CloseHandle(h);
        above
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_digits_map_without_layout_lookup() {
        assert_eq!(
            key_vk(Key::Char('s')).unwrap(),
            (VIRTUAL_KEY(b'S' as u16), vec![])
        );
        assert_eq!(
            key_vk(Key::Char('7')).unwrap(),
            (VIRTUAL_KEY(b'7' as u16), vec![])
        );
        assert_eq!(key_vk(Key::F(5)).unwrap().0, VIRTUAL_KEY(VK_F1.0 + 4));
    }

    #[test]
    #[ignore = "moves the real pointer"]
    fn injected_move_lands() {
        let _ = wingmode_core::Rect::default();
        let mut inj = SendInputInjector::new();
        let target = Point::new(400, 300);
        inj.pointer_move(target, Motion::Instant).unwrap();
        let p = cursor_pos().unwrap();
        assert!((p.x - 400).abs() <= 1 && (p.y - 300).abs() <= 1, "{p:?}");
    }
}
