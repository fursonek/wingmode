//! What the Island's window hears: the mouse, the keyboard and Windows itself.

use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_A, VK_BACK, VK_C,
    VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_M, VK_MENU,
    VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP, VK_V, VK_X,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, IDC_ARROW, IDC_HAND, IDC_IBEAM, LoadCursorW, SetCursor, WM_CHAR, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SETCURSOR, WM_SETFOCUS,
};

use super::{AeroEvent, FRAME_FAST_MS, INNER, send_event, with_inner};
use crate::island::typing::{Edit, Step};
use crate::island::{IslandHit, IslandView};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_CLOSE: u32 = 0x0010;
const MA_ACTIVATE: isize = 1;
const MA_NOACTIVATE: isize = 3;

thread_local! {
    /// The first half of a UTF-16 surrogate pair (emoji) waiting for its second half.
    static HIGH_SURROGATE: std::cell::Cell<u16> = const { std::cell::Cell::new(0) };
}

fn down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: read-only key state query.
    unsafe { (GetKeyState(i32::from(key.0)) as u16 & 0x8000) != 0 }
}

/// What a key means here. Letters come as `WM_CHAR` instead.
fn key_event(hwnd: HWND, key: VIRTUAL_KEY) -> Option<AeroEvent> {
    // AltGr is Ctrl+Alt: it types letters (ą, ę, ł), it is not a shortcut.
    let ctrl = down(VK_CONTROL) && !down(VK_MENU);
    let shift = down(VK_SHIFT);
    let paste = || {
        let text = read_clipboard_text(hwnd)?;
        Some(AeroEvent::Edit(Edit::Insert(text)))
    };
    let go = |step| Some(AeroEvent::Edit(Edit::Move(step, shift)));
    let erase = |step| Some(AeroEvent::Edit(Edit::Erase(step)));
    match key {
        VK_ESCAPE => Some(AeroEvent::Escape),
        VK_RETURN => Some(AeroEvent::Submit),
        VK_UP => Some(AeroEvent::HistoryUp),
        VK_DOWN => Some(AeroEvent::HistoryDown),
        VK_LEFT => go(if ctrl { Step::WordLeft } else { Step::Left }),
        VK_RIGHT => go(if ctrl { Step::WordRight } else { Step::Right }),
        VK_HOME => go(Step::Start),
        VK_END => go(Step::End),
        VK_BACK => erase(if ctrl { Step::WordLeft } else { Step::Left }),
        VK_DELETE if shift => Some(AeroEvent::Copy(true)),
        VK_DELETE => erase(if ctrl { Step::WordRight } else { Step::Right }),
        VK_INSERT if shift => paste(),
        VK_INSERT if ctrl => Some(AeroEvent::Copy(false)),
        VK_V if ctrl => paste(),
        VK_C if ctrl => Some(AeroEvent::Copy(false)),
        VK_X if ctrl => Some(AeroEvent::Copy(true)),
        VK_A if ctrl => Some(AeroEvent::Edit(Edit::SelectAll)),
        VK_M if ctrl => Some(AeroEvent::ToggleMic),
        _ => None,
    }
}

/// Plain text from the clipboard (`CF_UNICODETEXT`), on one line, for the typing field.
fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    const MAX_CHARS: usize = 2000;
    // SAFETY: standard OpenClipboard/GlobalLock/GlobalUnlock/CloseClipboard on our hwnd.
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() {
            return None;
        }
        let out = (|| {
            let h = GetClipboardData(CF_UNICODETEXT).ok()?;
            let mem = windows::Win32::Foundation::HGLOBAL(h.0);
            let byte_len = GlobalSize(mem);
            if byte_len < 2 {
                return None;
            }
            let ptr = GlobalLock(mem) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let max_u16 = (byte_len / 2).min(MAX_CHARS + 1);
            let slice = std::slice::from_raw_parts(ptr, max_u16);
            let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
            let raw = String::from_utf16_lossy(&slice[..end]);
            let _ = GlobalUnlock(mem);
            let cleaned: String = raw
                .chars()
                .map(|c| {
                    if matches!(c, '\r' | '\n' | '\t') {
                        ' '
                    } else {
                        c
                    }
                })
                .filter(|c| !c.is_control() && !wingmode_core::is_hidden_format_char(*c))
                .take(MAX_CHARS)
                .collect();
            let trimmed = cleaned.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })();
        let _ = CloseClipboard();
        out
    }
}

pub(super) unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    match msg {
        // Only typing takes the keyboard: talking, Stop, Approve and the result's buttons leave
        // the person's window focused.
        WM_MOUSEACTIVATE => {
            let wants_keys = INNER.with(|cell| {
                let Ok(b) = cell.try_borrow() else {
                    return false;
                };
                let Some(inner) = b.as_ref() else {
                    return false;
                };
                matches!(
                    inner.state.as_ref().map(|s| &s.view),
                    Some(IslandView::Type { .. })
                ) || inner.hovered == Some(IslandHit::Input)
            });
            return LRESULT(if wants_keys {
                MA_ACTIVATE
            } else {
                MA_NOACTIVATE
            });
        }
        // Alt+F4 would destroy the window: treat it as Esc.
        WM_CLOSE => {
            send_event(AeroEvent::Escape);
            return LRESULT(0);
        }
        WM_SETCURSOR => {
            let cursor = INNER.with(|cell| {
                let b = cell.try_borrow().ok()?;
                Some(match b.as_ref()?.hovered {
                    Some(IslandHit::Input) => IDC_IBEAM,
                    Some(IslandHit::Body) | None => IDC_ARROW,
                    Some(_) => IDC_HAND,
                })
            });
            if let Some(id) = cursor {
                // SAFETY: a standard system cursor.
                unsafe {
                    if let Ok(cur) = LoadCursorW(None, id) {
                        SetCursor(Some(cur));
                        return LRESULT(1);
                    }
                }
            }
        }
        WM_MOUSEMOVE => {
            let x = (lp.0 & 0xFFFF) as i16 as f32;
            with_inner(hwnd, |inner, post| {
                if inner.selecting
                    && let Some(at) = inner.text_at(x)
                {
                    let to = Edit::Move(Step::To(at), true);
                    post.events.push(AeroEvent::Edit(to));
                }
                if !inner.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    // SAFETY: asks for WM_MOUSELEAVE on our own window.
                    unsafe {
                        let _ = TrackMouseEvent(&mut tme);
                    }
                    inner.tracking_leave = true;
                }
                if inner.update_hover(post)
                    && inner.last_render.elapsed()
                        >= Duration::from_millis(u64::from(FRAME_FAST_MS))
                {
                    let moving = inner.render_now(false, post);
                    let _ = moving;
                    inner.pace(true);
                }
            });
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            with_inner(hwnd, |inner, post| {
                inner.tracking_leave = false;
                if inner.update_hover(post) {
                    let moving = inner.render_now(false, post);
                    let _ = moving;
                    inner.pace(true);
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let x = (lp.0 & 0xFFFF) as i16 as f32;
            let y = ((lp.0 >> 16) & 0xFFFF) as i16 as f32;
            with_inner(hwnd, |inner, post| {
                let s = inner.state.as_ref().map_or(1.0, |st| st.scale.max(0.5));
                let Some(h) = inner.hit_at(x / s, y / s) else {
                    return;
                };
                match h {
                    IslandHit::Glyph => {
                        inner.talk_down = true;
                        post.capture = Some(true);
                        post.events.push(AeroEvent::TalkDown);
                    }
                    IslandHit::Input => {
                        inner.focused = true;
                        post.focus = true;
                        post.events.push(AeroEvent::Click(h));
                        if let Some(at) = inner.text_at(x) {
                            inner.selecting = true;
                            post.capture = Some(true);
                            let to = Edit::Move(Step::To(at), down(VK_SHIFT));
                            post.events.push(AeroEvent::Edit(to));
                        }
                    }
                    _ => post.events.push(AeroEvent::Click(h)),
                }
            });
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            with_inner(hwnd, |inner, post| {
                if std::mem::take(&mut inner.selecting) {
                    post.capture = Some(false);
                }
                if std::mem::take(&mut inner.talk_down) {
                    post.capture = Some(false);
                    post.events.push(AeroEvent::TalkUp);
                }
            });
            return LRESULT(0);
        }
        WM_SETFOCUS | WM_KILLFOCUS => {
            let on = msg == WM_SETFOCUS;
            with_inner(hwnd, |inner, post| {
                inner.focused = on;
                post.events.push(AeroEvent::FocusChanged(on));
            });
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let ev = key_event(hwnd, VIRTUAL_KEY(wp.0 as u16));
            if let Some(e) = ev {
                send_event(e);
                return LRESULT(0);
            }
        }
        WM_CHAR => {
            let unit = wp.0 as u16;
            // Emoji arrive as two WM_CHARs (a surrogate pair): join them.
            let code = if (0xD800..0xDC00).contains(&unit) {
                HIGH_SURROGATE.with(|h| h.set(unit));
                return LRESULT(0);
            } else if (0xDC00..0xE000).contains(&unit) {
                let high = HIGH_SURROGATE.with(|h| h.replace(0));
                if high == 0 {
                    return LRESULT(0);
                }
                0x10000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(unit) - 0xDC00)
            } else {
                u32::from(unit)
            };
            // Ctrl+letter arrives as a control character and is dropped; AltGr letters pass.
            if let Some(ch) = char::from_u32(code)
                && !ch.is_control()
            {
                send_event(AeroEvent::Edit(Edit::Insert(ch.into())));
                return LRESULT(0);
            }
        }
        _ => {}
    }
    // SAFETY: default window proc for everything else.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}
