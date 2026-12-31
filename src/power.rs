//! Everything that means "Windows is saving energy, or nobody can see the desktop".

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Power::{
    EFFECTIVE_POWER_MODE, POWERBROADCAST_SETTING, PowerRegisterForEffectivePowerModeNotifications,
    RegisterPowerSettingNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_WINDOW_HANDLE, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
    WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use windows::core::GUID;

use crate::util::{Event, PauseReason, WM_APP_POWER_MODE, post, push};

const BATTERY_SAVER: GUID = GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5);
const ENERGY_SAVER: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);
const PLAN: GUID = GUID::from_u128(0x245d8541_3943_4422_b025_13a784f679b7);
const PLAN_POWER_SAVER: GUID = GUID::from_u128(0xa1841308_3541_4fab_bc81_f71556f20b4a);
const DISPLAY_STATE: GUID = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);

unsafe extern "system" fn mode_changed(mode: EFFECTIVE_POWER_MODE, _: *const core::ffi::c_void) {
    post(WM_APP_POWER_MODE, mode.0 as usize);
}

/// Subscribes `hwnd`; Windows also sends the current state right away.
pub fn register(hwnd: HWND) {
    // SAFETY: `hwnd` lives as long as the process, and so do these registrations.
    unsafe {
        for guid in [BATTERY_SAVER, ENERGY_SAVER, PLAN, DISPLAY_STATE] {
            let _ = RegisterPowerSettingNotification(
                HANDLE(hwnd.0),
                &guid,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            );
        }
        let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let mut registration = std::ptr::null_mut();
        let _ = PowerRegisterForEffectivePowerModeNotifications(
            2,
            Some(mode_changed),
            None,
            &mut registration,
        );
    }
}

/// The "power mode" slider: battery saver (0) and best efficiency (1) pause.
pub fn power_mode(mode: usize) {
    push(Event::Pause(PauseReason::PowerMode, mode <= 1));
}

pub fn power_broadcast(wparam: WPARAM, lparam: LPARAM) {
    match wparam.0 as u32 {
        PBT_APMSUSPEND => push(Event::Pause(PauseReason::Suspended, true)),
        PBT_APMRESUMEAUTOMATIC => push(Event::Pause(PauseReason::Suspended, false)),
        PBT_POWERSETTINGCHANGE => {
            // SAFETY: for this event `lparam` points to a POWERBROADCAST_SETTING followed by
            // `DataLength` bytes.
            let (guid, data) = unsafe {
                let setting = &*(lparam.0 as *const POWERBROADCAST_SETTING);
                let data =
                    std::slice::from_raw_parts(setting.Data.as_ptr(), setting.DataLength as usize);
                (setting.PowerSetting, data)
            };
            let number = data
                .first_chunk::<4>()
                .map_or(0, |b| u32::from_le_bytes(*b));
            if guid == BATTERY_SAVER {
                push(Event::Pause(PauseReason::Saver, number != 0));
            } else if guid == ENERGY_SAVER {
                push(Event::Pause(PauseReason::EnergySaver, number != 0));
            } else if guid == DISPLAY_STATE {
                push(Event::Pause(PauseReason::DisplayOff, number == 0));
            } else if guid == PLAN && data.len() >= 16 {
                // A GUID starts with its 32-bit first field, which is enough to tell plans apart.
                push(Event::Pause(
                    PauseReason::PowerPlan,
                    number == PLAN_POWER_SAVER.data1,
                ));
            }
        }
        _ => {}
    }
}

pub fn session_change(wparam: WPARAM) {
    match wparam.0 as u32 {
        WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => {
            push(Event::Pause(PauseReason::Locked, true));
        }
        WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => {
            push(Event::Pause(PauseReason::Locked, false));
        }
        _ => {}
    }
}
