//! UI Automation over COM.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
};
use windows::core::{BSTR, Interface};
use wingmode_core::{Error, Rect, Result, UiElement, UiSnapshot, UiTree};

use crate::MAX_ELEMENTS;

fn com(e: windows::core::Error) -> Error {
    Error::Other(format!("UI Automation: {e}"))
}

fn role(id: UIA_CONTROLTYPE_ID) -> &'static str {
    match id.0 {
        50000 => "button",
        50001 => "calendar",
        50002 => "checkbox",
        50003 => "combobox",
        50004 => "edit",
        50005 => "link",
        50006 => "image",
        50007 => "listitem",
        50008 => "list",
        50009 => "menu",
        50010 => "menubar",
        50011 => "menuitem",
        50012 => "progressbar",
        50013 => "radiobutton",
        50014 => "scrollbar",
        50015 => "slider",
        50016 => "spinner",
        50017 => "statusbar",
        50018 => "tab",
        50019 => "tabitem",
        50020 => "text",
        50021 => "toolbar",
        50022 => "tooltip",
        50023 => "tree",
        50024 => "treeitem",
        50025 => "custom",
        50026 => "group",
        50027 => "thumb",
        50028 => "datagrid",
        50029 => "dataitem",
        50030 => "document",
        50031 => "splitbutton",
        50032 => "window",
        50033 => "pane",
        50034 => "header",
        50035 => "headeritem",
        50036 => "table",
        50037 => "titlebar",
        50038 => "separator",
        50039 => "semanticzoom",
        50040 => "appbar",
        _ => "custom",
    }
}

/// Roles that carry no target and no content for the model.
fn noise(role: &str) -> bool {
    matches!(role, "scrollbar" | "thumb" | "separator" | "tooltip")
}

/// Containers listed only when they have a name.
fn container(role: &str) -> bool {
    matches!(
        role,
        "pane" | "group" | "custom" | "window" | "toolbar" | "menubar" | "statusbar" | "titlebar"
    )
}

fn string_prop(e: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Option<String> {
    // SAFETY: reads a cached property of a live COM object.
    let v: VARIANT = unsafe { e.GetCachedPropertyValue(id) }.ok()?;
    BSTR::try_from(&v).ok().map(|b| b.display().to_string())
}

fn bool_prop(e: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> bool {
    // SAFETY: as above.
    unsafe { e.GetCachedPropertyValue(id) }
        .ok()
        .and_then(|v| bool::try_from(&v).ok())
        .unwrap_or(false)
}

/// Snapshots the foreground window through UI Automation. Create it on the thread that uses it
/// (COM objects are not sent across threads).
pub struct UiaTree {
    auto: IUIAutomation,
    cache: IUIAutomationCacheRequest,
    condition: IUIAutomationCondition,
    own_pid: u32,
}

impl UiaTree {
    pub fn new() -> Result<Self> {
        // SAFETY: COM initialisation and object creation on this thread; every call below
        // only reads or builds UI Automation objects we own.
        unsafe {
            // S_FALSE (already initialised) and RPC_E_CHANGED_MODE are both usable here.
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
                .map_err(com)?;
            let cache = auto.CreateCacheRequest().map_err(com)?;
            for p in [
                UIA_NamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_ValueValuePropertyId,
                UIA_IsKeyboardFocusablePropertyId,
            ] {
                cache.AddProperty(p).map_err(com)?;
            }
            cache
                .SetAutomationElementMode(AutomationElementMode_None)
                .map_err(com)?;
            let control = auto.ControlViewCondition().map_err(com)?;
            let onscreen = auto
                .CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false))
                .map_err(com)?;
            let condition = auto.CreateAndCondition(&control, &onscreen).map_err(com)?;
            Ok(Self {
                auto,
                cache,
                condition,
                own_pid: GetCurrentProcessId(),
            })
        }
    }
}

impl UiTree for UiaTree {
    fn snapshot(&mut self, budget: Duration) -> Result<UiSnapshot> {
        // SAFETY: read-only query.
        let hwnd = unsafe { GetForegroundWindow() };
        self.snapshot_window(hwnd.0 as isize, budget)
    }

    fn try_invoke(&mut self, el: &UiElement) -> Result<bool> {
        if el.is_password || !el.enabled {
            return Ok(false);
        }
        let Some(live) = self.live_element_matching(el) else {
            return Ok(false);
        };
        // SAFETY: invokes semantic UIA patterns only on a verified non-self, non-password control.
        unsafe {
            match el.role.as_str() {
                "checkbox" => {
                    if let Ok(tog) =
                        live.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                        && tog.Toggle().is_ok()
                    {
                        return Ok(true);
                    }
                }
                "radiobutton" => {
                    if let Ok(sel) = live.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                        UIA_SelectionItemPatternId,
                    ) && sel.Select().is_ok()
                    {
                        return Ok(true);
                    }
                    if let Ok(tog) =
                        live.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                        && tog.Toggle().is_ok()
                    {
                        return Ok(true);
                    }
                }
                "tabitem" | "listitem" | "treeitem" | "dataitem" => {
                    if let Ok(sel) = live.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                        UIA_SelectionItemPatternId,
                    ) && sel.Select().is_ok()
                    {
                        return Ok(true);
                    }
                    if let Ok(inv) =
                        live.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                        && inv.Invoke().is_ok()
                    {
                        return Ok(true);
                    }
                }
                "combobox" => {
                    if let Ok(ec) = live.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    ) {
                        let st = ec.CurrentExpandCollapseState().unwrap_or_default();
                        let ok = if st == ExpandCollapseState_Collapsed {
                            ec.Expand().is_ok()
                        } else if st == ExpandCollapseState_Expanded {
                            ec.Collapse().is_ok()
                        } else {
                            false
                        };
                        if ok {
                            return Ok(true);
                        }
                    }
                }
                "button" | "menuitem" | "link" | "splitbutton" => {
                    if let Ok(inv) =
                        live.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                        && inv.Invoke().is_ok()
                    {
                        return Ok(true);
                    }
                    if let Ok(tog) =
                        live.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                        && tog.Toggle().is_ok()
                    {
                        return Ok(true);
                    }
                    if let Ok(ec) = live.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    ) {
                        let st = ec.CurrentExpandCollapseState().unwrap_or_default();
                        let ok = if st == ExpandCollapseState_Collapsed {
                            ec.Expand().is_ok()
                        } else if st == ExpandCollapseState_Expanded {
                            ec.Collapse().is_ok()
                        } else {
                            false
                        };
                        if ok {
                            return Ok(true);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    fn try_set_value(&mut self, el: &UiElement, text: &str) -> Result<bool> {
        if el.is_password || !el.enabled || !matches!(el.role.as_str(), "edit" | "combobox") {
            return Ok(false);
        }
        let Some(live) = self.live_element_matching(el) else {
            return Ok(false);
        };
        // SAFETY: writes text via ValuePattern only on a verified non-password edit/combobox.
        unsafe {
            let Ok(val) = live.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            else {
                return Ok(false);
            };
            let is_ro = val
                .CurrentIsReadOnly()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            if is_ro {
                return Ok(false);
            }
            let bstr = BSTR::from(text);
            Ok(val.SetValue(&bstr).is_ok())
        }
    }

    fn try_focus(&mut self, el: &UiElement) -> Result<bool> {
        if el.is_password || !el.enabled {
            return Ok(false);
        }
        let Some(live) = self.live_element_matching(el) else {
            return Ok(false);
        };
        // SAFETY: sets keyboard focus on a verified non-self, non-password live control.
        unsafe { Ok(live.SetFocus().is_ok()) }
    }
}

impl UiaTree {
    fn live_element_matching(&self, el: &UiElement) -> Option<IUIAutomationElement> {
        let c = el.center();
        // SAFETY: verifies the live element at `c` belongs to another process and matches
        // `el`'s role, name, and non-password status before invoking any UIA pattern.
        unsafe {
            let live = self.auto.ElementFromPoint(POINT { x: c.x, y: c.y }).ok()?;
            let pid = live.CurrentProcessId().ok()? as u32;
            if pid == self.own_pid {
                return None;
            }
            let is_pw = live
                .CurrentIsPassword()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            if is_pw {
                return None;
            }
            let cur_role = role(live.CurrentControlType().ok()?);
            if cur_role != el.role {
                return None;
            }
            let cur_name = wingmode_core::strip_format_chars(
                &live
                    .CurrentName()
                    .map(|b| b.display().to_string())
                    .unwrap_or_default(),
            )
            .trim()
            .to_string();
            if cur_name != el.name {
                return None;
            }
            Some(live)
        }
    }
}

impl UiaTree {
    /// Snapshots one top-level window (an `HWND` as a number) without bringing it forward.
    pub fn snapshot_window(&mut self, window: isize, budget: Duration) -> Result<UiSnapshot> {
        let t = Instant::now();
        let hwnd = HWND(window as *mut _);
        // SAFETY: read-only window queries and UI Automation calls on objects this struct
        // owns; buffers are locals.
        unsafe {
            if hwnd.0.is_null() {
                return Ok(UiSnapshot::default());
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == self.own_pid {
                // Never describe Wingmode to itself.
                return Ok(UiSnapshot::default());
            }
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
            let title = wingmode_core::strip_format_chars(&String::from_utf16_lossy(&buf[..n]));
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let win_rect = Rect::new(wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top);
            let app = wingmode_app_name(pid);

            if let Ok(a2) = self.auto.cast::<IUIAutomation2>() {
                let ms = budget.as_millis().clamp(50, 10_000) as u32;
                let _ = a2.SetTransactionTimeout(ms);
                let _ = a2.SetConnectionTimeout(ms);
            }
            let root = self.auto.ElementFromHandle(hwnd).map_err(com)?;
            let found = root
                .FindAllBuildCache(TreeScope_Descendants, &self.condition, &self.cache)
                .map_err(com)?;
            let len = found.Length().map_err(com)?.max(0);
            let mut elements = Vec::new();
            let mut truncated = false;
            for i in 0..len {
                let Ok(e) = found.GetElement(i) else { continue };
                let role = role(e.CachedControlType().unwrap_or_default());
                if noise(role) {
                    continue;
                }
                let r = e.CachedBoundingRectangle().unwrap_or_default();
                let bounds = Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
                if bounds.w <= 1 || bounds.h <= 1 || !crate::center_inside(bounds, win_rect) {
                    continue;
                }
                let name = wingmode_core::strip_format_chars(
                    &e.CachedName()
                        .map(|b| b.display().to_string())
                        .unwrap_or_default(),
                )
                .trim()
                .to_string();
                let is_password = bool_prop(&e, UIA_IsPasswordPropertyId);
                let value = if is_password {
                    None
                } else {
                    string_prop(&e, UIA_ValueValuePropertyId)
                        .map(|v| wingmode_core::strip_format_chars(&v))
                };
                let focusable = bool_prop(&e, UIA_IsKeyboardFocusablePropertyId);
                let has_text = !name.is_empty() || value.as_deref().is_some_and(|v| !v.is_empty());
                if container(role) && name.is_empty() {
                    continue;
                }
                if !has_text && !focusable && !matches!(role, "edit" | "document") {
                    continue;
                }
                if elements.len() == MAX_ELEMENTS {
                    truncated = true;
                    break;
                }
                elements.push(UiElement {
                    id: elements.len() as u32 + 1,
                    role: role.to_string(),
                    name,
                    value,
                    bounds,
                    enabled: e.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
                    focused: e
                        .CachedHasKeyboardFocus()
                        .map(|b| b.as_bool())
                        .unwrap_or(false),
                    is_password,
                });
            }
            Ok(UiSnapshot {
                app,
                title,
                window: Rect::new(wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top),
                elements,
                truncated,
                took_ms: t.elapsed().as_millis() as u32,
            })
        }
    }
}

/// The first visible top-level window whose title contains `query` (case-insensitive).
pub fn find_window(query: &str) -> Option<(isize, String)> {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, IsWindowVisible};
    use windows::core::BOOL;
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
            let title = String::from_utf16_lossy(&buf[..n as usize]);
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

/// The executable name of process `pid`, lowercase.
fn wingmode_app_name(pid: u32) -> String {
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
