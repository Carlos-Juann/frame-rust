//! Native Windows system tray icon (`Shell_NotifyIconW`) with RAII cleanup and
//! zero-dependency Win32 popup context menu (`Pause/Resume`, `Mute/Unmute`, `Reload`, `Exit`).

use std::cell::RefCell;
use std::collections::VecDeque;
use std::mem::size_of;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW,
    HICON, HMENU, HWND_MESSAGE, IDI_APPLICATION, LR_DEFAULTCOLOR, LoadIconW, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, PM_REMOVE, PeekMessageW, PostMessageW, RegisterClassW,
    SetForegroundWindow, SetWindowLongPtrW, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_LBUTTONDBLCLK,
    WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};
use windows::core::PCWSTR;

use crate::error::{Result, last_win32_err, win32_err};
use crate::raii::{OwnedHwnd, WindowClassGuard};

const WM_TRAY_CALLBACK: u32 = WM_APP + 42;
const TRAY_ICON_UID: u32 = 1;

const CMD_OPEN_UI: usize = 1000;
const CMD_TOGGLE_PAUSE: usize = 1001;
const CMD_TOGGLE_MUTE: usize = 1002;
const CMD_RELOAD: usize = 1003;
const CMD_EXIT: usize = 1004;

static NEXT_TRAY_CLASS_ID: AtomicUsize = AtomicUsize::new(1);

/// User action triggered from the Windows system tray icon menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayCommand {
    /// User clicked "Open frame-rust" or double-clicked the tray icon in UI mode.
    OpenUi,
    /// User clicked "Pause Wallpaper" / "Resume Wallpaper".
    TogglePause,
    /// User clicked "Mute Audio" / "Unmute Audio".
    ToggleMute,
    /// User clicked "Reload Wallpaper".
    Reload,
    /// User clicked "Exit frame-rust".
    Exit,
}

struct TraySharedState {
    has_ui: bool,
    paused: bool,
    muted: bool,
    queue: VecDeque<TrayCommand>,
}

/// RAII wrapper around a Win32 `HMENU` ensuring `DestroyMenu` runs on drop.
struct OwnedMenu(HMENU);

impl Drop for OwnedMenu {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: `self.0` was created by `CreatePopupMenu` and owned exclusively by `OwnedMenu`.
            unsafe {
                let _ = DestroyMenu(self.0);
            }
        }
    }
}

/// RAII wrapper around a custom Win32 `HICON` ensuring `DestroyIcon` runs on drop.
struct OwnedIcon(HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: `self.0` was created via `CreateIconFromResourceEx` and owned exclusively here.
            unsafe {
                let _ = DestroyIcon(self.0);
            }
        }
    }
}

/// Native Windows taskbar notification-area icon with automatic `NIM_DELETE` teardown.
pub struct SystemTrayIcon {
    // Field order: remove tray icon before destroying HWND, custom icon, and unregistering class.
    hwnd: OwnedHwnd,
    custom_icon: Option<OwnedIcon>,
    _class_guard: WindowClassGuard,
    state: Box<RefCell<TraySharedState>>,
    icon_added: bool,
}

impl SystemTrayIcon {
    /// Creates a hidden `HWND_MESSAGE` owner window and registers the tray icon with `tooltip`.
    pub fn new(tooltip: &str) -> Result<Self> {
        Self::new_internal(tooltip, false, None)
    }

    /// Creates a tray icon configured for the desktop GUI app (`Open frame-rust` menu item and
    /// left double-click reopening the UI window).
    pub fn new_with_ui(tooltip: &str) -> Result<Self> {
        Self::new_internal(tooltip, true, None)
    }

    /// Creates a UI-mode tray icon rendered from custom PNG bytes (`logo.png`) when provided.
    pub fn new_with_ui_and_icon(tooltip: &str, custom_icon_png: Option<&[u8]>) -> Result<Self> {
        Self::new_internal(tooltip, true, custom_icon_png)
    }

    fn new_internal(tooltip: &str, has_ui: bool, custom_icon_png: Option<&[u8]>) -> Result<Self> {
        // SAFETY: `GetModuleHandleW(None)` returns the calling executable's `HMODULE`.
        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|e| win32_err("GetModuleHandleW(tray)", e))?;
        let hinstance = HINSTANCE(hmodule.0);

        let class_id = NEXT_TRAY_CLASS_ID.fetch_add(1, Ordering::Relaxed);
        let class_name_wide = encode_wide(&format!("FrameRustTrayMsgWin_{class_id}"));

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance,
            lpszClassName: PCWSTR::from_raw(class_name_wide.as_ptr()),
            ..Default::default()
        };
        // SAFETY: `wc` holds a valid `tray_wnd_proc` and NUL-terminated UTF-16 `class_name_wide`.
        let atom = unsafe { RegisterClassW(&wc) };
        if atom == 0 {
            return Err(last_win32_err("RegisterClassW(tray)"));
        }
        // SAFETY: `class_name_wide` was just registered against `hinstance`.
        let class_guard = unsafe { WindowClassGuard::new(class_name_wide, hinstance) };

        let state = Box::new(RefCell::new(TraySharedState {
            has_ui,
            paused: false,
            muted: false,
            queue: VecDeque::new(),
        }));

        // SAFETY: Creating a message-only window (`HWND_MESSAGE`) using our registered class.
        let raw_hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_guard.as_pcwstr(),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| win32_err("CreateWindowExW(tray)", e))?;
        // SAFETY: `raw_hwnd` was just created on this thread and is owned by `OwnedHwnd`.
        let hwnd = unsafe { OwnedHwnd::from_raw(raw_hwnd) };

        let state_ptr = (&*state) as *const RefCell<TraySharedState> as isize;
        // SAFETY: `state` is heap-boxed and remains at a stable address for the lifetime of `Self`,
        // and `Drop` removes the tray icon and destroys `hwnd` before `state` is dropped.
        unsafe {
            let _ = SetWindowLongPtrW(hwnd.raw(), GWLP_USERDATA, state_ptr);
        }

        let custom_icon = custom_icon_png.and_then(|png| {
            // SAFETY: Windows Vista+ natively decodes PNG buffers passed to `CreateIconFromResourceEx`.
            unsafe { CreateIconFromResourceEx(png, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR) }
                .ok()
                .map(OwnedIcon)
        });
        let icon_override = custom_icon.as_ref().map(|i| i.0);

        let nid = build_notify_icon_data(hwnd.raw(), tooltip, icon_override)?;
        // SAFETY: `nid` has `cbSize == size_of::<NOTIFYICONDATAW>()` and valid `hWnd`.
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() };
        if !added {
            return Err(last_win32_err("Shell_NotifyIconW(NIM_ADD)"));
        }

        Ok(Self {
            hwnd,
            custom_icon,
            _class_guard: class_guard,
            state,
            icon_added: true,
        })
    }

    /// Updates menu checkmarks (`paused`, `muted`) and refreshes the tray tooltip text.
    pub fn update_status(&mut self, paused: bool, muted: bool, tooltip: &str) {
        {
            let mut st = self.state.borrow_mut();
            st.paused = paused;
            st.muted = muted;
        }
        let icon_override = self.custom_icon.as_ref().map(|i| i.0);
        if self.icon_added
            && let Ok(nid) = build_notify_icon_data(self.hwnd.raw(), tooltip, icon_override)
        {
            // SAFETY: `nid` is properly sized and references our live tray icon.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
            }
        }
    }

    /// Pumps pending Win32 messages for the tray window (non-blocking) and drains queued commands.
    pub fn poll_commands(&mut self) -> Vec<TrayCommand> {
        let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
        // SAFETY: `PeekMessageW` scoped to `self.hwnd.raw()` pumps only tray window messages.
        unsafe {
            while PeekMessageW(&mut msg, Some(self.hwnd.raw()), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let mut st = self.state.borrow_mut();
        st.queue.drain(..).collect()
    }
}

impl Drop for SystemTrayIcon {
    fn drop(&mut self) {
        if self.icon_added {
            let nid = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd.raw(),
                uID: TRAY_ICON_UID,
                ..Default::default()
            };
            // SAFETY: `NIM_DELETE` cleanly removes the notification icon from the taskbar.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            }
            self.icon_added = false;
        }
        // Clear GWLP_USERDATA before `OwnedHwnd` destroys the window so `tray_wnd_proc`
        // cannot dereference `state` during teardown.
        // SAFETY: `self.hwnd` is still valid until field drop runs after this `Drop::drop`.
        unsafe {
            let _ = SetWindowLongPtrW(self.hwnd.raw(), GWLP_USERDATA, 0);
        }
    }
}

fn build_notify_icon_data(
    hwnd: HWND,
    tooltip: &str,
    custom_icon: Option<HICON>,
) -> Result<NOTIFYICONDATAW> {
    let icon = match custom_icon {
        Some(h) => h,
        None => {
            // SAFETY: `LoadIconW(None, IDI_APPLICATION)` loads the standard system application icon.
            unsafe { LoadIconW(None, IDI_APPLICATION) }
                .map_err(|e| win32_err("LoadIconW(IDI_APPLICATION)", e))?
        }
    };
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_UID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: icon,
        ..Default::default()
    };
    let tip_wide: Vec<u16> = tooltip.encode_utf16().take(nid.szTip.len() - 1).collect();
    nid.szTip[..tip_wide.len()].copy_from_slice(&tip_wide);
    nid.szTip[tip_wide.len()] = 0;
    Ok(nid)
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TRAY_CALLBACK {
        let event = (lparam.0 as u32) & 0xFFFF;
        // SAFETY: `GWLP_USERDATA` points to `Box<RefCell<TraySharedState>>` while `SystemTrayIcon` is alive.
        let ptr =
            unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const RefCell<TraySharedState>;
        if !ptr.is_null() {
            // SAFETY: Pointer is non-null and cleared in `SystemTrayIcon::drop` before deallocation.
            let state_cell = unsafe { &*ptr };
            if event == WM_LBUTTONDBLCLK {
                let mut st = state_cell.borrow_mut();
                let cmd = if st.has_ui {
                    TrayCommand::OpenUi
                } else {
                    TrayCommand::TogglePause
                };
                st.queue.push_back(cmd);
                return LRESULT(0);
            }
            if event == WM_RBUTTONUP {
                let (has_ui, paused, muted) = {
                    let st = state_cell.borrow();
                    (st.has_ui, st.paused, st.muted)
                };
                if let Some(cmd) = show_tray_context_menu(hwnd, has_ui, paused, muted) {
                    state_cell.borrow_mut().queue.push_back(cmd);
                }
                return LRESULT(0);
            }
        }
    }
    // SAFETY: Standard Win32 fallback window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn show_tray_context_menu(
    hwnd: HWND,
    has_ui: bool,
    paused: bool,
    muted: bool,
) -> Option<TrayCommand> {
    // SAFETY: `CreatePopupMenu` returns an `HMENU` owned by `OwnedMenu` RAII guard.
    let raw_menu = unsafe { CreatePopupMenu() }.ok()?;
    let menu = OwnedMenu(raw_menu);

    let open_label = encode_wide("Open frame-rust");
    let pause_label = encode_wide(if paused {
        "Resume Wallpaper"
    } else {
        "Pause Wallpaper"
    });
    let mute_label = encode_wide(if muted { "Unmute Audio" } else { "Mute Audio" });
    let reload_label = encode_wide("Reload Wallpaper");
    let exit_label = encode_wide("Exit frame-rust");

    // SAFETY: All UTF-16 label buffers live through `AppendMenuW` and `TrackPopupMenu`.
    unsafe {
        if has_ui {
            let _ = AppendMenuW(
                menu.0,
                MF_STRING,
                CMD_OPEN_UI,
                PCWSTR::from_raw(open_label.as_ptr()),
            );
            let _ = AppendMenuW(menu.0, MF_SEPARATOR, 0, PCWSTR::null());
        }
        let _ = AppendMenuW(
            menu.0,
            MF_STRING | if paused { MF_CHECKED } else { MF_UNCHECKED },
            CMD_TOGGLE_PAUSE,
            PCWSTR::from_raw(pause_label.as_ptr()),
        );
        let _ = AppendMenuW(
            menu.0,
            MF_STRING | if muted { MF_CHECKED } else { MF_UNCHECKED },
            CMD_TOGGLE_MUTE,
            PCWSTR::from_raw(mute_label.as_ptr()),
        );
        let _ = AppendMenuW(
            menu.0,
            MF_STRING,
            CMD_RELOAD,
            PCWSTR::from_raw(reload_label.as_ptr()),
        );
        let _ = AppendMenuW(menu.0, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu.0,
            MF_STRING,
            CMD_EXIT,
            PCWSTR::from_raw(exit_label.as_ptr()),
        );

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Per Microsoft Learn (Q135788), call `SetForegroundWindow` before `TrackPopupMenu`
        // and post `WM_NULL` afterward so clicking outside cleanly dismisses the menu.
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu.0,
            TPM_RIGHTBUTTON | TPM_NONOTIFY | TPM_RETURNCMD,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));

        match chosen.0 as usize {
            CMD_OPEN_UI => Some(TrayCommand::OpenUi),
            CMD_TOGGLE_PAUSE => Some(TrayCommand::TogglePause),
            CMD_TOGGLE_MUTE => Some(TrayCommand::ToggleMute),
            CMD_RELOAD => Some(TrayCommand::Reload),
            CMD_EXIT => Some(TrayCommand::Exit),
            _ => None,
        }
    }
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_icon_registers_updates_polls_and_removes_cleanly() {
        // On interactive Windows desktops `Shell_NotifyIconW` succeeds; tolerate headless sessions
        // where explorer taskbar is absent while still exercising the full lifecycle when present.
        if let Ok(mut tray) = SystemTrayIcon::new("frame-rust test") {
            tray.update_status(true, false, "frame-rust test (paused)");
            assert!(tray.poll_commands().is_empty());
            drop(tray);
        }
    }
}
