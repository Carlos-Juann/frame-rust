//! Small shared pieces: wide strings and the UI thread's event queue.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP, WM_NULL};

pub const WM_APP_SHOW: u32 = WM_APP + 1;
pub const WM_APP_TRAY: u32 = WM_APP + 2;
pub const WM_APP_VIDEO_READY: u32 = WM_APP + 3;
pub const WM_APP_VIDEO_ERROR: u32 = WM_APP + 4;
pub const WM_APP_POWER_MODE: u32 = WM_APP + 5;

/// Window procedures only record what happened; the main loop acts on it.
#[derive(Debug)]
pub enum Event {
    Command(u16, u16),
    Slider,
    Tick,
    Pause(PauseReason, bool),
    ShellAdd(String, Vec<String>),
    Show,
    DesktopChanged,
    ExplorerRestarted,
    VideoReady(usize),
    VideoError(usize),
    TrayMenu,
    Named(Option<String>, String),
    Quit,
}

#[derive(Debug, Clone, Copy)]
pub enum PauseReason {
    Saver = 1,
    PowerPlan = 2,
    DisplayOff = 4,
    Suspended = 8,
    Locked = 16,
    EnergySaver = 32,
    PowerMode = 64,
}

/// One queue for the whole program: Explorer's calls need not arrive on the UI thread.
static QUEUE: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());

fn queue() -> MutexGuard<'static, VecDeque<Event>> {
    QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

static MAIN: AtomicIsize = AtomicIsize::new(0);

pub fn set_main_window(hwnd: HWND) {
    MAIN.store(hwnd.0 as isize, Ordering::SeqCst);
}

pub fn main_window() -> HWND {
    HWND(MAIN.load(Ordering::SeqCst) as *mut _)
}

/// Queues an event on the UI thread and wakes its message loop.
pub fn push(event: Event) {
    {
        let mut q = queue();
        if matches!(event, Event::Slider) && matches!(q.back(), Some(Event::Slider)) {
            return;
        }
        q.push_back(event);
    }
    post(WM_NULL, 0);
}

/// Posts a message to the main window; usable from any thread.
pub fn post(message: u32, wparam: usize) {
    // SAFETY: posting to a stale or null handle only returns an error.
    unsafe {
        let _ = PostMessageW(Some(main_window()), message, WPARAM(wparam), LPARAM(0));
    }
}

pub fn pop() -> Option<Event> {
    queue().pop_front()
}

pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Gives unused pages back to Windows.
pub fn trim_memory() {
    // SAFETY: the pseudo handle of this process is always valid.
    unsafe {
        let _ = EmptyWorkingSet(GetCurrentProcess());
    }
}
