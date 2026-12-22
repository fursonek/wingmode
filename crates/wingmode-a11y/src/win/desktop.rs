//! The windows of the desktop: which there are, which one is under a point, whose they are.

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOT, GA_ROOTOWNER, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW,
    GetForegroundWindow, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, WINDOW_EX_STYLE, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WindowFromPoint,
};
use windows::core::BOOL;
use wingmode_core::{Point, Rect, WindowInfo};

/// The desktop app draws its windows so that no screenshot shows them, so for a flight from the
/// command line they are not there either.
const OWN_APP: &str = "wingmode-app.exe";

/// The first visible top-level window whose title contains `query` (case-insensitive).
pub fn find_window(query: &str) -> Option<(isize, String)> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return None;
    }
    struct Search {
        needle: String,
        own_pid: u32,
        found: Option<(isize, String)>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `&mut Search` below, alive for the whole enumeration.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut buf = [0u16; 512];
        // SAFETY: read-only queries on a window EnumWindows handed us.
        let n = unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == search.own_pid {
                return BOOL(1);
            }
            GetWindowTextW(hwnd, &mut buf)
        };
        if n > 0 {
            let title =
                wingmode_core::strip_format_chars(&String::from_utf16_lossy(&buf[..n as usize]));
            if title.to_lowercase().contains(&search.needle) {
                search.found = Some((hwnd.0 as isize, title));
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
    };
    // SAFETY: the callback only uses `lparam` as the `Search` passed here.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)) };
    search.found
}

/// The visible windows, front first, without Wingmode's own. Dialogs, palettes, menus, the
/// taskbar and the desktop are marked [`minor`](WindowInfo::minor); store apps that Windows
/// keeps hidden are left out.
pub fn list_windows() -> Vec<WindowInfo> {
    struct List {
        own_pid: u32,
        front: HWND,
        found: Vec<WindowInfo>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` is the `&mut List` below, alive for the whole enumeration.
        let list = unsafe { &mut *(lparam.0 as *mut List) };
        // SAFETY: read-only queries on a window EnumWindows handed us; buffers are locals.
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || cloaked(hwnd) {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == list.own_pid {
                return BOOL(1);
            }
            let w = describe(hwnd, pid, list.front);
            if w.app != OWN_APP && w.bounds.area() > 0 {
                list.found.push(w);
            }
        }
        BOOL(1)
    }
    // SAFETY: read-only queries.
    let (own_pid, front) = unsafe { (GetCurrentProcessId(), GetForegroundWindow()) };
    let mut list = List {
        own_pid,
        front,
        found: Vec::new(),
    };
    // SAFETY: the callback only uses `lparam` as the `List` passed here.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut list as *mut List as isize)) };
    list.found
}

/// The top-level window a click at `p` goes to, whoever it belongs to.
pub(super) fn window_at(p: Point) -> Option<WindowInfo> {
    // SAFETY: read-only queries.
    unsafe {
        let hit = WindowFromPoint(POINT { x: p.x, y: p.y });
        if hit.0.is_null() {
            return None;
        }
        let root = match GetAncestor(hit, GA_ROOT) {
            r if r.0.is_null() => hit,
            r => r,
        };
        let mut pid = 0u32;
        GetWindowThreadProcessId(root, Some(&mut pid));
        let front = GetForegroundWindow();
        let mut w = describe(root, pid, front);
        // A drop-down or a menu that another process draws for the window in front (a web view)
        // is a part of it.
        w.front |= w.title.is_empty() && GetAncestor(root, GA_ROOTOWNER) == front;
        Some(w)
    }
}

/// Whether Explorer opens a file at one click: "Single-click to open an item" in its options.
pub(super) fn opens_on_click() -> bool {
    use windows::Win32::UI::Shell::{SHELLSTATEA, SHGetSetSettings, SSF_DOUBLECLICKINWEBVIEW};

    /// `fDoubleClickInWebView`, the sixth flag of the first field.
    const DOUBLE: i32 = 1 << 5;
    let mut state = SHELLSTATEA::default();
    // SAFETY: asks for one flag into a local; nothing is set.
    unsafe { SHGetSetSettings(Some(&mut state), SSF_DOUBLECLICKINWEBVIEW, false) };
    let flags = state._bitfield1;
    flags & DOUBLE == 0
}

/// Hidden by Windows although it counts as visible: a store app that is asleep, or a window on
/// another virtual desktop.
fn cloaked(hwnd: HWND) -> bool {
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

fn describe(hwnd: HWND, pid: u32, front: HWND) -> WindowInfo {
    let mut class = [0u16; 64];
    let mut title = [0u16; 512];
    // SAFETY: read-only queries; the buffers are locals.
    let (class, title, style, owned, minimized) = unsafe {
        let n = GetClassNameW(hwnd, &mut class).max(0) as usize;
        let class = String::from_utf16_lossy(&class[..n]);
        let n = GetWindowTextW(hwnd, &mut title).max(0) as usize;
        let title = String::from_utf16_lossy(&title[..n]);
        (
            class,
            wingmode_core::strip_format_chars(&title).trim().to_string(),
            WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32),
            GetWindow(hwnd, GW_OWNER).is_ok(),
            IsIconic(hwnd).as_bool(),
        )
    };
    let shell = matches!(
        class.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    );
    WindowInfo {
        app: app_of(pid),
        console: class == "ConsoleWindowClass",
        minor: owned || shell || title.is_empty() || style.contains(WS_EX_TOOLWINDOW),
        see_through: style.0 & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) != 0,
        title,
        front: hwnd == front,
        minimized,
        bounds: visible_bounds(hwnd),
        private: false,
        handle: hwnd.0 as isize,
    }
}

/// Where a window is drawn: its frame without the invisible resize border and shadow.
fn visible_bounds(hwnd: HWND) -> Rect {
    let mut r = RECT::default();
    // SAFETY: read-only queries into a local.
    unsafe {
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut r as *mut RECT as *mut _,
            std::mem::size_of::<RECT>() as u32,
        )
        .is_err()
        {
            let _ = GetWindowRect(hwnd, &mut r);
        }
    }
    Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

/// The executable name of process `pid`, lowercase.
pub(super) fn app_of(pid: u32) -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;
    // SAFETY: opens the process for a name query only and closes the handle.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok =
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len)
                .is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return String::new();
        }
        String::from_utf16_lossy(&path[..len as usize])
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or_default()
            .to_lowercase()
    }
}
