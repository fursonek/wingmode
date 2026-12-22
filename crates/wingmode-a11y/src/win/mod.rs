//! UI Automation over COM.

mod desktop;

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
use wingmode_core::{Error, Point, Rect, Result, UiElement, UiSnapshot, UiTree, WindowInfo};

pub use desktop::{find_window, list_windows};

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

/// How many parents a hit test climbs from the label or icon under the pointer to the control
/// that would take the click.
const MAX_CLIMB: usize = 5;
/// Longest a single live question (what is under the pointer, what has the keyboard) may take.
const PROBE_BUDGET_MS: u32 = 400;
/// Longest the search for the pages of a window behind the front one may take.
const PAGES_BUDGET: Duration = Duration::from_millis(400);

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

    fn element_at(&mut self, p: Point) -> Result<Option<UiElement>> {
        self.probe_timeout();
        // SAFETY: read-only query; the returned object is ours to release.
        let live = unsafe { self.auto.ElementFromPoint(POINT { x: p.x, y: p.y }) }.map_err(com)?;
        Ok(self.describe(&live, true))
    }

    fn focused(&mut self) -> Result<Option<UiElement>> {
        self.probe_timeout();
        // SAFETY: read-only query; the returned object is ours to release.
        let live = unsafe { self.auto.GetFocusedElement() }.map_err(com)?;
        Ok(self.describe(&live, false))
    }

    fn windows(&mut self) -> Vec<WindowInfo> {
        list_windows()
    }

    fn window_at(&mut self, p: Point) -> Option<WindowInfo> {
        desktop::window_at(p)
    }

    fn pages_in(&mut self, w: &WindowInfo) -> Vec<String> {
        self.probe_timeout();
        self.page_addresses(w.handle).unwrap_or_default()
    }

    fn opens_on_click(&mut self) -> bool {
        desktop::opens_on_click()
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
                    {
                        // Invoke can block until a modal it opened closes, then time out.
                        // The press may well have happened: never follow it with a click.
                        return match inv.Invoke() {
                            Ok(()) => Ok(true),
                            Err(e) => Err(Error::Other(format!(
                                "pressed, but it did not answer ({e}); look before pressing again"
                            ))),
                        };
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
                    {
                        // Invoke can block until a modal it opened closes, then time out.
                        // The press may well have happened: never follow it with a click.
                        return match inv.Invoke() {
                            Ok(()) => Ok(true),
                            Err(e) => Err(Error::Other(format!(
                                "pressed, but it did not answer ({e}); look before pressing again"
                            ))),
                        };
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
        // Comboboxes (Windows Search, address bars, mail To: fields) only suggest and
        // autocomplete on real keystrokes, so they are typed into, never set.
        if el.is_password || !el.enabled || el.role != "edit" {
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
    fn probe_timeout(&self) {
        if let Ok(a2) = self.auto.cast::<IUIAutomation2>() {
            // SAFETY: sets timeouts on the automation object this struct owns.
            unsafe {
                let _ = a2.SetTransactionTimeout(PROBE_BUDGET_MS);
                let _ = a2.SetConnectionTimeout(PROBE_BUDGET_MS);
            }
        }
    }

    /// The addresses of the web pages in a browser's window. Looks through the browser's own
    /// controls and never into a page, which may hold thousands.
    fn page_addresses(&self, window: isize) -> windows::core::Result<Vec<String>> {
        let t = Instant::now();
        let mut found = Vec::new();
        // SAFETY: read-only queries on a window of another program; the condition, the request
        // and the elements are ours to release.
        unsafe {
            let request = self.auto.CreateCacheRequest()?;
            request.AddProperty(UIA_ControlTypePropertyId)?;
            request.AddProperty(UIA_ValueValuePropertyId)?;
            let all = self.auto.ControlViewCondition()?;
            let mut level = vec![self.auto.ElementFromHandle(HWND(window as *mut _))?];
            while !level.is_empty() && t.elapsed() < PAGES_BUDGET {
                let mut next = Vec::new();
                for e in &level {
                    let Ok(inside) = e.FindAllBuildCache(TreeScope_Children, &all, &request) else {
                        continue;
                    };
                    for i in 0..inside.Length().unwrap_or(0) {
                        let Ok(e) = inside.GetElement(i) else {
                            continue;
                        };
                        if e.CachedControlType() != Ok(UIA_DocumentControlTypeId) {
                            next.push(e);
                            continue;
                        }
                        let address = string_prop(&e, UIA_ValueValuePropertyId).unwrap_or_default();
                        if !address.trim().is_empty() {
                            found.push(address);
                        }
                    }
                }
                level = next;
            }
        }
        Ok(found)
    }

    /// Reads one live element. With `climb`, a label or icon stands for the control it sits
    /// in: a web button's text is its own element, and the click goes to the button.
    fn describe(&self, live: &IUIAutomationElement, climb: bool) -> Option<UiElement> {
        // SAFETY: reads current properties of live elements and walks to their parents.
        unsafe {
            if live.CurrentProcessId().ok()? as u32 == self.own_pid {
                return None;
            }
            let first = self.read_live(live)?;
            // A cell of a file list is a field that shows the file's name; the click opens the
            // row it is in.
            let cell = first.role == "edit" && !first.focused;
            if !climb || (first.actionable() && !cell) {
                return Some(first);
            }
            let walker = self.auto.ControlViewWalker().ok()?;
            if cell {
                let row = walker.GetParentElement(live).ok();
                let row = row.and_then(|p| self.read_live(&p));
                return Some(match row {
                    Some(r) if matches!(r.role.as_str(), "listitem" | "dataitem") => r,
                    _ => first,
                });
            }
            let mut at = live.clone();
            for _ in 0..MAX_CLIMB {
                let Ok(parent) = walker.GetParentElement(&at) else {
                    break;
                };
                let Some(e) = self.read_live(&parent) else {
                    break;
                };
                if matches!(e.role.as_str(), "document" | "window") {
                    break;
                }
                if e.actionable() {
                    return Some(e);
                }
                at = parent;
            }
            Some(first)
        }
    }

    /// The current properties of `live`, without an id (it belongs to no snapshot).
    fn read_live(&self, live: &IUIAutomationElement) -> Option<UiElement> {
        // SAFETY: reads current properties of a live COM object.
        unsafe {
            let r = live.CurrentBoundingRectangle().unwrap_or_default();
            let is_password = live.CurrentIsPassword().is_ok_and(|b| b.as_bool());
            let value = (!is_password)
                .then(|| live.GetCurrentPropertyValue(UIA_ValueValuePropertyId).ok())
                .flatten()
                .and_then(|v| BSTR::try_from(&v).ok())
                .map(|b| wingmode_core::strip_format_chars(&b.display().to_string()));
            Some(UiElement {
                id: 0,
                role: role(live.CurrentControlType().ok()?).to_string(),
                name: wingmode_core::strip_format_chars(
                    &live
                        .CurrentName()
                        .map(|b| b.display().to_string())
                        .unwrap_or_default(),
                )
                .trim()
                .to_string(),
                value,
                bounds: Rect::new(r.left, r.top, r.right - r.left, r.bottom - r.top),
                enabled: live.CurrentIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
                focused: live.CurrentHasKeyboardFocus().is_ok_and(|b| b.as_bool()),
                is_password,
            })
        }
    }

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
            let title = title.trim().to_string();
            let mut wr = RECT::default();
            let _ = GetWindowRect(hwnd, &mut wr);
            let win_rect = Rect::new(wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top);
            let app = desktop::app_of(pid);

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
                // Past the cap only what has to be blacked out still counts.
                if elements.len() >= MAX_ELEMENTS && !is_password {
                    truncated = true;
                    continue;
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
