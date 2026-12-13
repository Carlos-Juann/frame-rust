//! Native Win32 RAII top-level window for the `frame-ui` desktop manager.
//!
//! Avoids heavyweight windowing dependencies (`winit`/`tao`) by owning a single
//! dark-mode-styled Win32 HWND that implements [`HasWindowHandle`] directly for `wry`.

use std::cell::Cell;
use std::mem::size_of;
use std::num::NonZeroIsize;
use std::sync::atomic::{AtomicUsize, Ordering};

use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetClientRect, GetWindowLongPtrW, IDC_ARROW, IDI_APPLICATION, LoadCursorW, LoadIconW,
    MINMAXINFO, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_RESTORE, SW_SHOW,
    SetForegroundWindow, SetWindowLongPtrW, ShowWindow, TranslateMessage, UnregisterClassW,
    WINDOW_EX_STYLE, WM_CLOSE, WM_GETMINMAXINFO, WM_SIZE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    WS_VISIBLE,
};
use windows::core::{BOOL, PCWSTR};

static NEXT_UI_CLASS_ID: AtomicUsize = AtomicUsize::new(1);

const MIN_WINDOW_WIDTH: i32 = 960;
const MIN_WINDOW_HEIGHT: i32 = 640;

struct UiWindowState {
    close_requested: Cell<bool>,
    resized: Cell<Option<(u32, u32)>>,
}

/// Top-level native Windows window hosting the `frame-ui` WebView2 interface.
pub struct UiWindow {
    hwnd: HWND,
    hinstance: HINSTANCE,
    class_name_wide: Vec<u16>,
    state: Box<UiWindowState>,
}

impl UiWindow {
    /// Creates and shows a native dark-themed desktop window with initial size `width x height`.
    pub fn new(title: &str, width: i32, height: i32) -> Result<Self, String> {
        // SAFETY: `GetModuleHandleW(None)` retrieves the calling module handle.
        let hmodule = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("GetModuleHandleW(ui) failed: {e}"))?;
        let hinstance = HINSTANCE(hmodule.0);

        let class_id = NEXT_UI_CLASS_ID.fetch_add(1, Ordering::Relaxed);
        let class_name_wide = encode_wide(&format!("FrameRustUiWindow_{class_id}"));
        let title_wide = encode_wide(title);

        // SAFETY: Loading standard Win32 cursor/icon and solid dark background brush (`#12151B`).
        let (cursor, icon, bg_brush) = unsafe {
            let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
            let icon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
            let bg = CreateSolidBrush(COLORREF(0x001B_1512));
            (cursor, icon, bg)
        };

        let wc = WNDCLASSW {
            lpfnWndProc: Some(ui_wnd_proc),
            hInstance: hinstance,
            hCursor: cursor,
            hIcon: icon,
            hbrBackground: bg_brush,
            lpszClassName: PCWSTR::from_raw(class_name_wide.as_ptr()),
            ..Default::default()
        };

        // SAFETY: `wc` holds a valid window procedure and NUL-terminated UTF-16 class name.
        let atom = unsafe { RegisterClassW(&wc) };
        if atom == 0 {
            return Err("RegisterClassW(ui) failed".to_string());
        }

        let state = Box::new(UiWindowState {
            close_requested: Cell::new(false),
            resized: Cell::new(None),
        });

        // SAFETY: Creating an overlapped top-level desktop window using our registered class.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR::from_raw(class_name_wide.as_ptr()),
                PCWSTR::from_raw(title_wide.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                width.max(MIN_WINDOW_WIDTH),
                height.max(MIN_WINDOW_HEIGHT),
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| {
            // SAFETY: Roll back class registration if window creation fails.
            unsafe {
                let _ =
                    UnregisterClassW(PCWSTR::from_raw(class_name_wide.as_ptr()), Some(hinstance));
            }
            format!("CreateWindowExW(ui) failed: {e}")
        })?;

        let state_ptr = (&*state) as *const UiWindowState as isize;
        // SAFETY: `state` is heap-boxed and remains valid until after `DestroyWindow` in `Drop`.
        unsafe {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr);
        }

        apply_dark_titlebar(hwnd);

        // SAFETY: Show and focus the newly created window.
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }

        Ok(Self {
            hwnd,
            hinstance,
            class_name_wide,
            state,
        })
    }

    /// Returns the physical client area `(width, height)` in pixels.
    #[must_use]
    pub fn client_size(&self) -> (u32, u32) {
        let mut rect = RECT::default();
        // SAFETY: `self.hwnd` is a valid live window owned by `Self`.
        let ok = unsafe { GetClientRect(self.hwnd, &mut rect) }.is_ok();
        if ok {
            (
                (rect.right - rect.left).max(1) as u32,
                (rect.bottom - rect.top).max(1) as u32,
            )
        } else {
            (1280, 800)
        }
    }

    /// Restores and brings this window to the foreground.
    pub fn focus(&self) {
        // SAFETY: `self.hwnd` is a valid top-level window owned by `Self`.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    /// Pumps pending Win32 messages on the current thread (non-blocking).
    pub fn pump_messages(&self) {
        let mut msg = MSG::default();
        // SAFETY: Standard thread-local non-blocking Win32 message loop for WebView2 + UI window.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    /// Returns `true` if the user clicked the window close button (`WM_CLOSE`).
    #[must_use]
    pub fn take_close_requested(&self) -> bool {
        self.state.close_requested.replace(false)
    }

    /// Returns the latest client size if the window was resized since the last check.
    #[must_use]
    pub fn take_resized(&self) -> Option<(u32, u32)> {
        self.state.resized.take()
    }
}

impl HasWindowHandle for UiWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw_hwnd = NonZeroIsize::new(self.hwnd.0 as isize).ok_or(HandleError::Unavailable)?;
        let mut handle = Win32WindowHandle::new(raw_hwnd);
        handle.hinstance = NonZeroIsize::new(self.hinstance.0 as isize);
        // SAFETY: `self.hwnd` remains valid for the entire lifetime of `&self`.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}

impl Drop for UiWindow {
    fn drop(&mut self) {
        // SAFETY: Clear `GWLP_USERDATA` before destroying the window so `ui_wnd_proc` never
        // dereferences `self.state` during teardown, then destroy the window and class.
        unsafe {
            let _ = SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            let _ = UnregisterClassW(
                PCWSTR::from_raw(self.class_name_wide.as_ptr()),
                Some(self.hinstance),
            );
        }
    }
}

fn apply_dark_titlebar(hwnd: HWND) {
    let dark = BOOL(1);
    // `#171B22` in Win32 COLORREF (0x00BBGGRR) matching the UI top chrome bar.
    let caption_color: u32 = 0x0022_1B17;
    let border_color: u32 = 0x0038_2C26;
    // SAFETY: DWM attributes ignore unsupported attributes gracefully on older Windows 10 builds.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            std::ptr::from_ref(&dark).cast(),
            size_of::<BOOL>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            std::ptr::from_ref(&caption_color).cast(),
            size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            std::ptr::from_ref(&border_color).cast(),
            size_of::<u32>() as u32,
        );
    }
}

unsafe extern "system" fn ui_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: `GWLP_USERDATA` points to `Box<UiWindowState>` while `UiWindow` is alive.
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const UiWindowState;
    if !ptr.is_null() {
        // SAFETY: Pointer is cleared in `UiWindow::drop` before deallocation.
        let state = unsafe { &*ptr };
        match msg {
            WM_CLOSE => {
                state.close_requested.set(true);
                return LRESULT(0);
            }
            WM_SIZE => {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                if w > 0 && h > 0 {
                    state.resized.set(Some((w, h)));
                }
            }
            WM_GETMINMAXINFO => {
                let info = lparam.0 as *mut MINMAXINFO;
                if !info.is_null() {
                    // SAFETY: Windows guarantees `lparam` points to a valid `MINMAXINFO` struct for `WM_GETMINMAXINFO`.
                    unsafe {
                        (*info).ptMinTrackSize.x = MIN_WINDOW_WIDTH;
                        (*info).ptMinTrackSize.y = MIN_WINDOW_HEIGHT;
                    }
                    return LRESULT(0);
                }
            }
            _ => {}
        }
    }
    // SAFETY: Standard Win32 fallback procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn encode_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
