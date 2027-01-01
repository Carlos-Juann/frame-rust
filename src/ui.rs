//! The control window, the name prompt and the tray icon, all plain Win32 controls.

use std::cell::{Cell, RefCell};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateFontIndirectW, HBRUSH, HFONT, UpdateWindow,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{
    BST_CHECKED, ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus, VK_DELETE};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::power;
use crate::util::*;

pub const ID_PLAYLISTS: u16 = 100;
pub const ID_FILES: u16 = 101;
pub const ID_NEW: u16 = 102;
pub const ID_RENAME: u16 = 103;
pub const ID_DELETE: u16 = 104;
pub const ID_REMOVE: u16 = 105;
pub const ID_PREV: u16 = 106;
pub const ID_PLAY: u16 = 107;
pub const ID_STOP: u16 = 108;
pub const ID_NEXT: u16 = 109;
pub const ID_MUTE: u16 = 110;
pub const ID_TIMER: u16 = 111;
pub const ID_ALIGN: u16 = 112;
pub const ID_MIRROR: u16 = 113;
pub const ID_ALL: u16 = 114;
pub const ID_X: u16 = 115;
pub const ID_Y: u16 = 116;
pub const ID_MENU: u16 = 117;
pub const ID_STATUS: u16 = 118;
pub const ID_X_VALUE: u16 = 119;
pub const ID_Y_VALUE: u16 = 120;
pub const ID_OPEN: u16 = 121;
pub const ID_EXIT: u16 = 122;
pub const ID_SHUFFLE: u16 = 123;
pub const ID_STARTUP: u16 = 124;

const MAIN_CLASS: PCWSTR = w!("FrameRustLiteMain");
const PROMPT_CLASS: PCWSTR = w!("FrameRustLitePrompt");
const TBM_GETPOS: u32 = WM_USER;
const TBM_SETPOS: u32 = WM_USER + 5;
const TBM_SETRANGE: u32 = WM_USER + 6;

thread_local! {
    static FONT: Cell<isize> = const { Cell::new(0) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// The open name prompt.
    static PROMPT: Cell<isize> = const { Cell::new(0) };
    /// The playlist it renames; `None` for a new one.
    static RENAMING: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn instance() -> windows::Win32::Foundation::HINSTANCE {
    // SAFETY: the handle of the running module is always available.
    unsafe { GetModuleHandleW(None) }.unwrap_or_default().into()
}

/// Scales a length designed at 96 DPI.
fn dp(v: i32) -> i32 {
    // SAFETY: no arguments.
    v * unsafe { GetDpiForSystem() } as i32 / 96
}

fn icon() -> HICON {
    // SAFETY: resource 1 of this module is the application icon.
    unsafe { LoadIconW(Some(instance()), PCWSTR(std::ptr::without_provenance(1))) }
        .unwrap_or_default()
}

fn child(
    parent: HWND,
    class: PCWSTR,
    text: &str,
    style: u32,
    ex: WINDOW_EX_STYLE,
    id: u16,
    r: (i32, i32, i32, i32),
) {
    let text = wide(text);
    // SAFETY: strings outlive the call; `parent` is a window of this thread.
    unsafe {
        if let Ok(hwnd) = CreateWindowExW(
            ex,
            class,
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            dp(r.0),
            dp(r.1),
            dp(r.2),
            dp(r.3),
            Some(parent),
            Some(HMENU(id as usize as *mut _)),
            Some(instance()),
            None,
        ) {
            let font = FONT.get() as usize;
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font)), Some(LPARAM(1)));
        }
    }
}

fn label(parent: HWND, text: &str, id: u16, r: (i32, i32, i32, i32)) {
    child(parent, w!("STATIC"), text, 0, WINDOW_EX_STYLE(0), id, r);
}

fn button(parent: HWND, text: &str, id: u16, r: (i32, i32, i32, i32)) {
    let style = WS_TABSTOP.0 | BS_PUSHBUTTON as u32;
    child(parent, w!("BUTTON"), text, style, WINDOW_EX_STYLE(0), id, r);
}

fn check(parent: HWND, text: &str, id: u16, r: (i32, i32, i32, i32)) {
    let style = WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32;
    child(parent, w!("BUTTON"), text, style, WINDOW_EX_STYLE(0), id, r);
}

fn list(parent: HWND, style: u32, id: u16, r: (i32, i32, i32, i32)) {
    let style = WS_TABSTOP.0 | WS_VSCROLL.0 | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32 | style;
    child(parent, w!("LISTBOX"), "", style, WS_EX_CLIENTEDGE, id, r);
}

fn combo(parent: HWND, items: &[&str], id: u16, r: (i32, i32, i32, i32)) {
    let style = WS_TABSTOP.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32;
    child(parent, w!("COMBOBOX"), "", style, WINDOW_EX_STYLE(0), id, r);
    for item in items {
        let text = wide(item);
        send(parent, id, CB_ADDSTRING, 0, text.as_ptr() as isize);
    }
}

fn slider(parent: HWND, id: u16, r: (i32, i32, i32, i32)) {
    child(
        parent,
        w!("msctls_trackbar32"),
        "",
        WS_TABSTOP.0,
        WINDOW_EX_STYLE(0),
        id,
        r,
    );
    send(parent, id, TBM_SETRANGE, 1, 100 << 16);
}

pub fn item(parent: HWND, id: u16) -> HWND {
    // SAFETY: a missing control yields an error, mapped to a null handle.
    unsafe { GetDlgItem(Some(parent), i32::from(id)) }.unwrap_or_default()
}

pub fn send(parent: HWND, id: u16, message: u32, wparam: usize, lparam: isize) -> isize {
    // SAFETY: callers pass the pointer types each control message documents.
    unsafe {
        SendMessageW(
            item(parent, id),
            message,
            Some(WPARAM(wparam)),
            Some(LPARAM(lparam)),
        )
        .0
    }
}

pub fn set_text(parent: HWND, id: u16, text: &str) {
    let text = wide(text);
    // SAFETY: `text` is NUL-terminated.
    unsafe {
        let _ = SetWindowTextW(item(parent, id), PCWSTR(text.as_ptr()));
    }
}

pub fn text_of(parent: HWND, id: u16) -> String {
    let mut text = [0u16; 16];
    // SAFETY: the buffer is writable.
    let len = unsafe { GetWindowTextW(item(parent, id), &mut text) };
    String::from_utf16_lossy(&text[..len.max(0) as usize])
}

pub fn has_focus(parent: HWND, id: u16) -> bool {
    // SAFETY: no arguments.
    unsafe { GetFocus() == item(parent, id) }
}

pub fn set_check(parent: HWND, id: u16, on: bool) {
    send(parent, id, BM_SETCHECK, usize::from(on), 0);
}

pub fn checked(parent: HWND, id: u16) -> bool {
    send(parent, id, BM_GETCHECK, 0, 0) == BST_CHECKED.0 as isize
}

pub fn slider_pos(parent: HWND, id: u16) -> u8 {
    send(parent, id, TBM_GETPOS, 0, 0).clamp(0, 100) as u8
}

pub fn set_slider(parent: HWND, id: u16, value: u8) {
    send(parent, id, TBM_SETPOS, 1, isize::from(value));
}

pub fn fill_list(parent: HWND, id: u16, items: impl Iterator<Item = String>) {
    send(parent, id, LB_RESETCONTENT, 0, 0);
    for text in items {
        let text = wide(&text);
        send(parent, id, LB_ADDSTRING, 0, text.as_ptr() as isize);
    }
}

/// Positions selected in a multiple-selection list.
pub fn selected(parent: HWND, id: u16) -> Vec<usize> {
    let count = send(parent, id, LB_GETCOUNT, 0, 0).max(0) as usize;
    (0..count)
        .filter(|&i| send(parent, id, LB_GETSEL, i, 0) > 0)
        .collect()
}

pub fn confirm(owner: HWND, question: &str) -> bool {
    let question = wide(question);
    // SAFETY: strings are NUL-terminated.
    unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(question.as_ptr()),
            w!("frame-rust lite"),
            MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
        ) == IDYES
    }
}

pub fn inform(owner: HWND, message: &str) {
    let message = wide(message);
    // SAFETY: strings are NUL-terminated.
    unsafe {
        MessageBoxW(
            Some(owner),
            PCWSTR(message.as_ptr()),
            w!("frame-rust lite"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

fn register(class: PCWSTR, procedure: WNDPROC) {
    let class = WNDCLASSW {
        lpfnWndProc: procedure,
        hInstance: instance(),
        hIcon: icon(),
        // SAFETY: loading a stock cursor.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as usize as *mut _),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: the structure is complete and its strings are static.
    unsafe {
        RegisterClassW(&class);
    }
}

fn frame_window(class: PCWSTR, title: &str, w: i32, h: i32, owner: Option<HWND>) -> HWND {
    let title = wide(title);
    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let mut area = windows::Win32::Foundation::RECT {
        left: 0,
        top: 0,
        right: dp(w),
        bottom: dp(h),
    };
    // SAFETY: the class is registered and the strings outlive the call.
    unsafe {
        let _ = AdjustWindowRectEx(&mut area, style, false, WINDOW_EX_STYLE(0));
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            PCWSTR(title.as_ptr()),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            area.right - area.left,
            area.bottom - area.top,
            owner,
            None,
            Some(instance()),
            None,
        )
    }
    .unwrap_or_default()
}

fn title() -> String {
    format!(
        "frame-rust lite {}",
        env!("CARGO_PKG_VERSION").replace('+', ".")
    )
}

/// Closes a running copy of another version, so that opening this one is enough to update.
/// Returns whether there was one.
pub fn close_other_version() -> bool {
    // SAFETY: the class name is static and the buffer is writable.
    unsafe {
        let Ok(other) = FindWindowW(MAIN_CLASS, None) else {
            return false;
        };
        let mut text = [0u16; 64];
        let len = GetWindowTextW(other, &mut text).max(0) as usize;
        if String::from_utf16_lossy(&text[..len]) == title() {
            return false;
        }
        let exit = WPARAM(usize::from(ID_EXIT));
        PostMessageW(Some(other), WM_COMMAND, exit, LPARAM(0)).is_ok()
    }
}

/// Creates the control window, hidden.
pub fn create_main() -> HWND {
    let init = INITCOMMONCONTROLSEX {
        dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_BAR_CLASSES,
    };
    // SAFETY: plain initialisation calls with valid structures.
    unsafe {
        let _ = InitCommonControlsEx(&init);
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let _ = SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            Some((&raw mut metrics).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let font: HFONT = CreateFontIndirectW(&metrics.lfMessageFont);
        FONT.set(font.0 as isize);
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
    }
    register(MAIN_CLASS, Some(main_proc));
    register(PROMPT_CLASS, Some(prompt_proc));
    let w = frame_window(MAIN_CLASS, &title(), 660, 500, None);

    label(w, "Playlists", 0, (12, 10, 190, 18));
    list(w, 0, ID_PLAYLISTS, (12, 30, 200, 250));
    button(w, "Nueva", ID_NEW, (12, 286, 58, 26));
    button(w, "Renombrar", ID_RENAME, (74, 286, 80, 26));
    button(w, "Borrar", ID_DELETE, (158, 286, 54, 26));

    label(
        w,
        "Archivos (clic derecho en el Explorador para agregar)",
        0,
        (224, 10, 424, 18),
    );
    let multi = (LBS_EXTENDEDSEL | LBS_WANTKEYBOARDINPUT) as u32;
    list(w, multi, ID_FILES, (224, 30, 424, 250));
    button(w, "Quitar de la lista", ID_REMOVE, (224, 286, 130, 26));
    label(w, "", ID_STATUS, (12, 320, 530, 18));
    check(w, "Aleatorio", ID_SHUFFLE, (556, 319, 92, 20));

    button(w, "⏮ Anterior", ID_PREV, (12, 344, 100, 30));
    button(w, "▶ Play", ID_PLAY, (116, 344, 90, 30));
    button(w, "⏹ Stop", ID_STOP, (210, 344, 90, 30));
    button(w, "⏭ Siguiente", ID_NEXT, (304, 344, 100, 30));
    check(w, "Silenciar", ID_MUTE, (416, 349, 90, 20));
    label(w, "Minutos:", 0, (510, 351, 56, 18));
    let digits = WS_TABSTOP.0 | (ES_NUMBER | ES_AUTOHSCROLL) as u32;
    child(
        w,
        w!("EDIT"),
        "",
        digits,
        WS_EX_CLIENTEDGE,
        ID_TIMER,
        (570, 347, 78, 24),
    );
    send(
        w,
        ID_TIMER,
        windows::Win32::UI::Controls::EM_SETLIMITTEXT,
        5,
        0,
    );

    label(w, "Alineación:", 0, (12, 390, 70, 18));
    let aligns = [
        "Cover (llenar)",
        "Contain (entera)",
        "Stretch",
        "Center (1:1)",
        "Best Fit",
    ];
    combo(w, &aligns, ID_ALIGN, (88, 386, 140, 200));
    label(w, "Espejo:", 0, (244, 390, 50, 18));
    let mirrors = ["No", "Horizontal", "Vertical", "Ambos"];
    combo(w, &mirrors, ID_MIRROR, (298, 386, 110, 200));
    check(w, "TODOS", ID_ALL, (424, 388, 80, 20));

    label(w, "Posición horizontal", 0, (12, 424, 120, 18));
    slider(w, ID_X, (136, 420, 150, 28));
    label(w, "", ID_X_VALUE, (290, 424, 40, 18));
    label(w, "vertical", 0, (340, 424, 52, 18));
    slider(w, ID_Y, (396, 420, 150, 28));
    label(w, "", ID_Y_VALUE, (550, 424, 40, 18));

    check(
        w,
        "Agregar al menú contextual del Explorador",
        ID_MENU,
        (12, 464, 300, 20),
    );
    check(w, "Iniciar con Windows", ID_STARTUP, (340, 464, 200, 20));
    w
}

pub fn show(hwnd: HWND) {
    // SAFETY: `hwnd` is the main window.
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = UpdateWindow(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Opens the name prompt; the answer arrives as `Event::Named`.
pub fn prompt(owner: HWND, title: &str, current: &str, playlist: Option<String>) {
    close_prompt();
    let w = frame_window(PROMPT_CLASS, title, 320, 90, Some(owner));
    let edit_style = WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
    child(
        w,
        w!("EDIT"),
        current,
        edit_style,
        WS_EX_CLIENTEDGE,
        10,
        (12, 12, 296, 24),
    );
    let default = WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32;
    child(
        w,
        w!("BUTTON"),
        "Aceptar",
        default,
        WINDOW_EX_STYLE(0),
        IDOK.0 as u16,
        (130, 50, 86, 28),
    );
    button(w, "Cancelar", IDCANCEL.0 as u16, (222, 50, 86, 28));
    PROMPT.set(w.0 as isize);
    RENAMING.set(playlist);
    send(w, 10, windows::Win32::UI::Controls::EM_SETSEL, 0, -1);
    show(w);
    // SAFETY: the edit box was just created.
    unsafe {
        let _ = SetFocus(Some(item(w, 10)));
    }
}

fn close_prompt() {
    let hwnd = PROMPT.replace(0);
    if hwnd != 0 {
        // SAFETY: the prompt is a window of this thread.
        unsafe {
            let _ = DestroyWindow(HWND(hwnd as *mut _));
        }
    }
}

/// Window that should get dialog keyboard handling (Tab, Enter, Esc) for this message.
pub fn dialog_for(main: HWND, message: &MSG) -> HWND {
    let prompt = HWND(PROMPT.get() as *mut _);
    // SAFETY: both handles are checked by the calls.
    unsafe {
        if !prompt.is_invalid()
            && (message.hwnd == prompt || IsChild(prompt, message.hwnd).as_bool())
        {
            prompt
        } else {
            main
        }
    }
}

unsafe extern "system" fn prompt_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as i32;
            if id == IDOK.0 {
                let mut text = [0u16; 128];
                // SAFETY: the buffer is writable.
                let len = unsafe { GetWindowTextW(item(hwnd, 10), &mut text) };
                let name = String::from_utf16_lossy(&text[..len.max(0) as usize]);
                push(Event::Named(RENAMING.take(), name));
                close_prompt();
            } else if id == IDCANCEL.0 {
                close_prompt();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            close_prompt();
            LRESULT(0)
        }
        // SAFETY: forwarding the unchanged message.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn tray_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        hIcon: icon(),
        ..Default::default()
    };
    for (to, from) in data.szTip.iter_mut().zip(wide("frame-rust lite")) {
        *to = from;
    }
    data
}

pub fn add_tray(hwnd: HWND) {
    // SAFETY: the structure is complete.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &tray_data(hwnd));
    }
}

pub fn remove_tray(hwnd: HWND) {
    // SAFETY: the structure is complete.
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &tray_data(hwnd));
    }
}

/// Shows the tray menu and queues the chosen command.
pub fn tray_menu(hwnd: HWND, muted: bool) {
    // SAFETY: the menu is destroyed before returning.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let mute_flags = if muted { MF_CHECKED } else { MF_UNCHECKED };
        for (id, text, flags) in [
            (ID_OPEN, "Abrir", MF_STRING),
            (0, "", MF_SEPARATOR),
            (ID_PREV, "Anterior", MF_STRING),
            (ID_PLAY, "Play", MF_STRING),
            (ID_STOP, "Stop", MF_STRING),
            (ID_NEXT, "Siguiente", MF_STRING),
            (ID_MUTE, "Silenciar", MF_STRING | mute_flags),
            (0, "", MF_SEPARATOR),
            (ID_EXIT, "Salir", MF_STRING),
        ] {
            let text = wide(text);
            let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(text.as_ptr()));
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        );
        let _ = DestroyMenu(menu);
        if choice.0 > 0 {
            // Code 1 marks a tray command: the mute box has not toggled by itself.
            push(Event::Command(choice.0 as u16, 1));
        }
    }
}

unsafe extern "system" fn main_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let low = (wparam.0 & 0xFFFF) as u16;
    let high = ((wparam.0 >> 16) & 0xFFFF) as u16;
    match message {
        WM_COMMAND => {
            // IDCANCEL is Esc through the dialog handling: hide, like the close button.
            if i32::from(low) == IDCANCEL.0 {
                // SAFETY: own window.
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
                trim_memory();
            } else {
                push(Event::Command(low, high));
            }
        }
        WM_HSCROLL => push(Event::Slider),
        WM_VKEYTOITEM => {
            if low == VK_DELETE.0 {
                push(Event::Command(ID_REMOVE, 0));
                return LRESULT(-2);
            }
            return LRESULT(-1);
        }
        WM_TIMER => push(Event::Tick),
        WM_CLOSE => {
            // SAFETY: own window.
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            trim_memory();
            return LRESULT(0);
        }
        WM_ENDSESSION => push(Event::Quit),
        WM_DISPLAYCHANGE => push(Event::DesktopChanged),
        WM_POWERBROADCAST => {
            power::power_broadcast(wparam, lparam);
            return LRESULT(1);
        }
        WM_WTSSESSION_CHANGE => power::session_change(wparam),
        WM_APP_POWER_MODE => power::power_mode(wparam.0),
        WM_APP_SHOW => push(Event::Show),
        WM_APP_VIDEO_READY => push(Event::VideoReady(wparam.0)),
        WM_APP_VIDEO_ERROR => push(Event::VideoError(wparam.0)),
        WM_APP_TRAY => match lparam.0 as u32 {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => push(Event::Show),
            WM_RBUTTONUP => push(Event::TrayMenu),
            _ => {}
        },
        _ if message == TASKBAR_CREATED.get() && message != 0 => push(Event::ExplorerRestarted),
        // SAFETY: forwarding the unchanged message.
        _ => return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
    LRESULT(0)
}

/// Enables or disables a group of controls.
pub fn enable(parent: HWND, ids: &[u16], on: bool) {
    for &id in ids {
        // SAFETY: a null handle is ignored.
        unsafe {
            let _ = EnableWindow(item(parent, id), on);
        }
    }
}
