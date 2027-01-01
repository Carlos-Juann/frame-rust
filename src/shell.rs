//! Explorer's right-click menu. Each playlist gets an `IExecuteCommand` class in HKCU, so a
//! selection of any size arrives in one call, without installing anything.

use std::cell::RefCell;

use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_FAIL, POINT};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CoRegisterClassObject, CoRevokeClassObject, CoTaskMemFree, IClassFactory,
    IClassFactory_Impl, REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegGetValueW, RegSetValueExW,
};
use windows::Win32::UI::Shell::{
    IExecuteCommand, IExecuteCommand_Impl, IObjectWithSelection, IObjectWithSelection_Impl,
    IShellItemArray, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SIGDN_FILESYSPATH,
};
use windows::core::{BOOL, GUID, PCWSTR, PWSTR, Ref, Result, implement};
use windows_core::{IUnknown, Interface};

use crate::model::{IMAGE_EXTENSIONS, Library, VIDEO_EXTENSIONS};
use crate::util::{Event, push, wide};

const VERB: &str = "FrameRustLite";
const MENU_KEY: &str = "Software\\Classes\\FrameRustLite.Menu";

/// Class of the menu entry of one playlist; 0 is "new playlist".
fn class_id(class: u32) -> GUID {
    let id = class.to_be_bytes();
    GUID::from_values(
        0x7c1f_4a2e,
        0x5b3d,
        0x4e8a,
        [0x9a, 0x61, 0x66, 0x6d, id[0], id[1], id[2], id[3]],
    )
}

/// Stable number for a playlist id (FNV-1a), so that the menu still points to the right list
/// when the order changes.
fn class_of(id: &str) -> u32 {
    id.bytes().fold(0x811c_9dc5, |h: u32, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

fn braced(guid: GUID) -> String {
    format!("{{{guid:?}}}")
}

#[implement(IExecuteCommand, IObjectWithSelection)]
struct Command {
    /// Empty for "new playlist".
    playlist: String,
    selection: RefCell<Option<IShellItemArray>>,
}

impl IObjectWithSelection_Impl for Command_Impl {
    fn SetSelection(&self, items: Ref<'_, IShellItemArray>) -> Result<()> {
        *self.selection.borrow_mut() = items.cloned();
        Ok(())
    }

    fn GetSelection(&self, riid: *const GUID, out: *mut *mut core::ffi::c_void) -> Result<()> {
        let items = self.selection.borrow();
        let items = items
            .as_ref()
            .ok_or_else(|| windows::core::Error::from(E_FAIL))?;
        // SAFETY: COM guarantees `riid` and `out` are valid.
        unsafe { items.query(riid, out).ok() }
    }
}

impl IExecuteCommand_Impl for Command_Impl {
    fn SetKeyState(&self, _: u32) -> Result<()> {
        Ok(())
    }
    fn SetParameters(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn SetPosition(&self, _: &POINT) -> Result<()> {
        Ok(())
    }
    fn SetShowWindow(&self, _: i32) -> Result<()> {
        Ok(())
    }
    fn SetNoShowUI(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
    fn SetDirectory(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }

    fn Execute(&self) -> Result<()> {
        let items = self.selection.borrow_mut().take();
        let Some(items) = items else {
            return Ok(());
        };
        let mut files = Vec::new();
        // SAFETY: each returned string is read and then freed with the COM allocator.
        unsafe {
            for i in 0..items.GetCount()? {
                if let Ok(name) = items
                    .GetItemAt(i)
                    .and_then(|item| item.GetDisplayName(SIGDN_FILESYSPATH))
                {
                    if let Ok(path) = name.to_string() {
                        files.push(path);
                    }
                    CoTaskMemFree(Some(PWSTR::as_ptr(&name).cast()));
                }
            }
        }
        push(Event::ShellAdd(self.playlist.clone(), files));
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory {
    playlist: String,
}

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, IUnknown>,
        riid: *const GUID,
        out: *mut *mut core::ffi::c_void,
    ) -> Result<()> {
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let command: IExecuteCommand = Command {
            playlist: self.playlist.clone(),
            selection: RefCell::new(None),
        }
        .into();
        // SAFETY: COM guarantees `riid` and `out` are valid.
        unsafe { command.query(riid, out).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

fn create_key(path: &str) -> Option<HKEY> {
    let path = wide(path);
    let mut key = HKEY::default();
    // SAFETY: `path` is NUL-terminated and `key` is a valid out pointer.
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            None,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
    };
    status.is_ok().then_some(key)
}

/// Writes a string value; an empty `name` is the key's default value.
fn set(path: &str, name: &str, value: &str) {
    let Some(key) = create_key(path) else { return };
    let name = wide(name);
    let data: Vec<u8> = wide(value).iter().flat_map(|u| u.to_le_bytes()).collect();
    // SAFETY: the name is NUL-terminated and `data` includes the terminator.
    unsafe {
        let _ = RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(&data));
        let _ = RegCloseKey(key);
    }
}

fn set_number(path: &str, name: &str, value: u32) {
    let Some(key) = create_key(path) else { return };
    let name = wide(name);
    // SAFETY: the name is NUL-terminated.
    unsafe {
        let _ = RegSetValueExW(
            key,
            PCWSTR(name.as_ptr()),
            None,
            REG_DWORD,
            Some(&value.to_le_bytes()),
        );
        let _ = RegCloseKey(key);
    }
}

fn delete(path: &str) {
    let path = wide(path);
    // SAFETY: only keys this program creates are passed in.
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()));
    }
}

fn verb_keys() -> impl Iterator<Item = String> {
    IMAGE_EXTENSIONS
        .iter()
        .chain(&VIDEO_EXTENSIONS)
        .map(|e| format!("Software\\Classes\\SystemFileAssociations\\.{e}\\shell\\{VERB}"))
}

fn entry(exe: &str, key: &str, label: &str, class: u32) {
    let key = format!("{MENU_KEY}\\shell\\{key}");
    let class = braced(class_id(class));
    // `&` would be read as a keyboard shortcut marker.
    set(&key, "MUIVerb", &label.replace('&', "&&"));
    set(&key, "MultiSelectModel", "Player");
    set(&format!("{key}\\command"), "DelegateExecute", &class);
    let server = format!("Software\\Classes\\CLSID\\{class}\\LocalServer32");
    set(&server, "", &format!("\"{exe}\" -shell"));
}

fn remove_keys(library: &Library) {
    verb_keys().for_each(|k| delete(&k));
    delete(MENU_KEY);
    for &class in library.menu_classes.iter().chain(&[0]) {
        delete(&format!(
            "Software\\Classes\\CLSID\\{}",
            braced(class_id(class))
        ));
    }
}

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn starts_with_windows() -> bool {
    let (path, name) = (wide(RUN_KEY), wide(VERB));
    // SAFETY: both strings are NUL-terminated; no data is asked for.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(path.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        )
    }
    .is_ok()
}

/// Adds or removes the entry that starts this exe, in the tray, at sign-in.
pub fn set_start_with_windows(on: bool) {
    let exe = std::env::current_exe().map(|p| p.to_string_lossy().into_owned());
    if on && let Ok(exe) = exe {
        set(RUN_KEY, VERB, &format!("\"{exe}\" --minimized"));
        return;
    }
    let name = wide(VERB);
    if let Some(key) = create_key(RUN_KEY) {
        // SAFETY: the name is NUL-terminated.
        unsafe {
            let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
            let _ = RegCloseKey(key);
        }
    }
}

/// The classes this process serves to Explorer.
#[derive(Default)]
pub struct Menu {
    cookies: Vec<u32>,
}

impl Menu {
    /// Rewrites the menu to match the playlists, or removes it when turned off.
    pub fn update(&mut self, library: &mut Library) {
        for cookie in self.cookies.drain(..) {
            // SAFETY: cookie returned by CoRegisterClassObject.
            unsafe {
                let _ = CoRevokeClassObject(cookie);
            }
        }
        remove_keys(library);
        library.menu_classes.clear();
        let exe = std::env::current_exe()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if library.context_menu && !exe.is_empty() {
            for key in verb_keys() {
                set(&key, "MUIVerb", "Agregar a frame-rust lite");
                set(&key, "Icon", &exe);
                set(&key, "MultiSelectModel", "Player");
                set(&key, "ExtendedSubCommandsKey", "FrameRustLite.Menu");
            }
            for (i, playlist) in library.playlists.iter().enumerate() {
                let class = class_of(&playlist.id);
                entry(&exe, &format!("p{i:04}"), &playlist.name, class);
                self.register(class, &playlist.id);
                library.menu_classes.push(class);
            }
            entry(&exe, "z_new", "Nueva lista…", 0);
            set_number(&format!("{MENU_KEY}\\shell\\z_new"), "CommandFlags", 0x20);
            self.register(0, "");
        }
        // SAFETY: no item pointers are passed for this event.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }

    fn register(&mut self, class: u32, playlist: &str) {
        let factory: IClassFactory = Factory {
            playlist: playlist.to_string(),
        }
        .into();
        // SAFETY: COM keeps its own reference to the factory until revoked.
        if let Ok(cookie) = unsafe {
            CoRegisterClassObject(
                &class_id(class),
                &factory,
                CLSCTX_LOCAL_SERVER,
                REGCLS_MULTIPLEUSE,
            )
        } {
            self.cookies.push(cookie);
        }
    }
}
