//! Wallpaper windows behind the desktop icons, on Windows 10 and Windows 11 (24H2 included).
//! The probing follows frame-rust's `desktop-host/src/embed.rs`.

use std::cell::Cell;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, EnumDisplayMonitors, HDC, HMONITOR, MapWindowPoints, PAINTSTRUCT,
    RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RedrawWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, EnumWindows, FindWindowExW,
    FindWindowW, GWL_EXSTYLE, GWL_STYLE, GWLP_USERDATA, GetClientRect, GetWindowLongPtrW,
    LWA_ALPHA, RegisterClassW, SMTO_ABORTIFHUNG, SMTO_NORMAL, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SendMessageTimeoutW, SetLayeredWindowAttributes,
    SetParent, SetWindowLongPtrW, SetWindowPos, WM_ERASEBKGND, WM_NCCREATE, WM_NCDESTROY, WM_PAINT,
    WNDCLASSW, WS_CHILD, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, w};

use crate::model::Framing;
use crate::picture;

const CLASS: PCWSTR = w!("FrameRustLiteWall");

/// What a wallpaper window paints with GDI. `None` leaves it black (video draws over it).
#[derive(Clone)]
pub struct Picture {
    pub path: String,
    pub framing: Framing,
}

struct Target {
    parent: HWND,
    behind: Option<HWND>,
}

/// What each wallpaper window remembers.
struct State {
    picture: Option<Picture>,
    /// Picture windows of the raised desktop are fed with `UpdateLayeredWindow`: Windows 11 24H2
    /// does not show what GDI draws in them.
    pushed: bool,
    dirty: bool,
    width: i32,
    height: i32,
}

/// One wallpaper window and its monitor size in pixels.
#[derive(Clone, Copy)]
pub struct Wall {
    pub hwnd: HWND,
    pub width: u32,
    pub height: u32,
    behind: Option<HWND>,
}

pub fn register_class() {
    let class = WNDCLASSW {
        lpfnWndProc: Some(wall_proc),
        // SAFETY: the handle of the running module is always available.
        hInstance: unsafe { GetModuleHandleW(None) }.unwrap_or_default().into(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    // SAFETY: `class` is fully initialised and its strings are static.
    unsafe {
        RegisterClassW(&class);
    }
}

fn find_child(parent: Option<HWND>, after: Option<HWND>, class: PCWSTR) -> Option<HWND> {
    // SAFETY: class is a static NUL-terminated string.
    unsafe { FindWindowExW(parent, after, class, None) }
        .ok()
        .filter(|h| !h.is_invalid())
}

unsafe extern "system" fn find_classic(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if find_child(Some(hwnd), None, w!("SHELLDLL_DefView")).is_some()
        && let Some(worker) = find_child(None, Some(hwnd), w!("WorkerW"))
    {
        // SAFETY: `lparam` is the `Cell` owned by `target` for the length of the enumeration.
        unsafe { &*(lparam.0 as *const Cell<isize>) }.set(worker.0 as isize);
    }
    BOOL(1)
}

fn target() -> Option<Target> {
    // SAFETY: static class name; the handle is checked.
    let progman = unsafe { FindWindowW(w!("Progman"), None) }.ok()?;
    let mut result = 0usize;
    for (wparam, lparam) in [(0xD, 0x1), (0, 0)] {
        // SAFETY: the usual request for Explorer to create its wallpaper layer, with a timeout.
        unsafe {
            SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(wparam),
                LPARAM(lparam),
                SMTO_NORMAL | SMTO_ABORTIFHUNG,
                1000,
                Some(&mut result),
            );
        }
    }
    // SAFETY: reading the style of a window we just found.
    let ex = unsafe { GetWindowLongPtrW(progman, GWL_EXSTYLE) } as u32;
    let view = find_child(Some(progman), None, w!("SHELLDLL_DefView"));
    let child_worker = find_child(Some(progman), None, w!("WorkerW"));
    let raised = ex & WS_EX_NOREDIRECTIONBITMAP.0 != 0 || child_worker.is_some();
    if view.is_some() && raised {
        return Some(Target {
            parent: progman,
            behind: view,
        });
    }
    let classic = Cell::new(0isize);
    // SAFETY: the callback only runs during this call, while `classic` is alive.
    unsafe {
        let _ = EnumWindows(Some(find_classic), LPARAM(&raw const classic as isize));
    }
    if classic.get() != 0 {
        return Some(Target {
            parent: HWND(classic.get() as *mut _),
            behind: None,
        });
    }
    Some(match child_worker {
        Some(worker) => Target {
            parent: worker,
            behind: None,
        },
        None => Target {
            parent: progman,
            behind: view,
        },
    })
}

unsafe extern "system" fn collect_monitor(
    _: HMONITOR,
    _: HDC,
    rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    // SAFETY: Windows passes a valid rectangle; `lparam` is the vector owned by `monitors`.
    unsafe { (*(lparam.0 as *mut Vec<RECT>)).push(*rect) };
    BOOL(1)
}

fn monitors() -> Vec<RECT> {
    let mut list: Vec<RECT> = Vec::new();
    // SAFETY: the callback only runs during this call, while `list` is alive.
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM(&raw mut list as isize),
        );
    }
    list
}

/// Creates one window per monitor behind the icons, all painting `picture`.
pub fn create(picture: Option<&Picture>) -> Vec<Wall> {
    let Some(target) = target() else {
        return Vec::new();
    };
    monitors()
        .into_iter()
        .filter_map(|m| create_one(&target, m, picture.cloned()))
        .collect()
}

fn create_one(target: &Target, monitor: RECT, picture: Option<Picture>) -> Option<Wall> {
    let (width, height) = (monitor.right - monitor.left, monitor.bottom - monitor.top);
    let pushed = target.behind.is_some() && picture.is_some();
    let data = Box::into_raw(Box::new(State {
        picture,
        pushed,
        dirty: pushed,
        width,
        height,
    }));
    // SAFETY: the class is registered; `data` is taken over by the window in WM_NCCREATE.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!(""),
            WS_POPUP,
            monitor.left,
            monitor.top,
            width,
            height,
            None,
            None,
            None,
            Some(data as *const _),
        )
    }
    .ok()?;
    // SAFETY: `hwnd` is the window just created by this thread.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        SetWindowLongPtrW(
            hwnd,
            GWL_STYLE,
            ((style & !WS_POPUP.0) | WS_CHILD.0) as isize,
        );
        if target.behind.is_some() {
            // Raised desktop: a child of Progman only shows when it is layered.
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as isize);
            if !pushed {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            }
        }
        if SetParent(hwnd, Some(target.parent)).is_err() {
            let _ = DestroyWindow(hwnd);
            return None;
        }
        let mut origin = [POINT {
            x: monitor.left,
            y: monitor.top,
        }];
        MapWindowPoints(None, Some(target.parent), &mut origin);
        let mut flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        if target.behind.is_none() {
            flags |= SWP_NOZORDER;
        }
        let _ = SetWindowPos(
            hwnd,
            target.behind,
            origin[0].x,
            origin[0].y,
            width,
            height,
            flags,
        );
    }
    Some(Wall {
        hwnd,
        width: width as u32,
        height: height as u32,
        behind: target.behind,
    })
}

fn state(hwnd: HWND) -> Option<&'static mut State> {
    // SAFETY: the pointer is the box stored at creation, freed in WM_NCDESTROY; wallpaper
    // windows are only touched by the UI thread.
    unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut() }
}

/// Changes the picture a window shows; it is drawn once the queue is idle.
pub fn set_picture(wall: &Wall, picture: Picture) {
    let Some(state) = state(wall.hwnd) else {
        return;
    };
    state.picture = Some(picture);
    if state.pushed {
        state.dirty = true;
    } else {
        // SAFETY: a stale handle only makes the call fail.
        unsafe {
            let _ = RedrawWindow(
                Some(wall.hwnd),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }
}

/// Draws the pictures that changed. Called when no input is waiting, so that dragging a
/// slider does not decode the picture once per step.
pub fn flush(walls: &[Wall]) {
    let mut drawn = false;
    for wall in walls {
        if let Some(state) = state(wall.hwnd)
            && state.dirty
        {
            state.dirty = false;
            picture::push(wall.hwnd, state.width, state.height, state.picture.as_ref());
            drawn = true;
        }
    }
    if drawn {
        crate::util::trim_memory();
    }
}

/// Puts the windows back right behind the icons if Explorer reordered them.
pub fn keep_behind_icons(walls: &[Wall]) {
    for wall in walls {
        if let Some(view) = wall.behind {
            // SAFETY: stale handles only make the call fail.
            unsafe {
                let _ = SetWindowPos(
                    wall.hwnd,
                    Some(view),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

pub fn destroy(walls: &mut Vec<Wall>) {
    for wall in walls.drain(..) {
        // SAFETY: windows created by this thread; destroying a stale handle only fails.
        unsafe {
            let _ = DestroyWindow(wall.hwnd);
        }
    }
}

unsafe extern "system" fn wall_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA holds the box passed at creation until WM_NCDESTROY frees it.
    unsafe {
        match message {
            WM_NCCREATE => {
                let create = &*(lparam.0 as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            }
            WM_NCDESTROY => {
                let data = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
                if !data.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(data));
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                let mut client = RECT::default();
                let _ = GetClientRect(hwnd, &mut client);
                let picture = state(hwnd).and_then(|s| s.picture.as_ref());
                picture::paint(dc, client, picture);
                let _ = EndPaint(hwnd, &paint);
                crate::util::trim_memory();
                return LRESULT(0);
            }
            _ => {}
        }
        DefWindowProcW(hwnd, message, wparam, lparam)
    }
}
