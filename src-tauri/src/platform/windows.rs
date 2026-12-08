use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use super::display_local_path;

const CRED_TYPE_GENERIC: u32 = 1;
const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;
const ERROR_NOT_FOUND: i32 = 1168;
const SW_SHOWNORMAL: i32 = 1;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

#[repr(C)]
struct Credential {
    flags: u32,
    kind: u32,
    target: *mut u16,
    comment: *mut u16,
    last_written: [u32; 2],
    blob_size: u32,
    blob: *mut u8,
    persist: u32,
    attributes_count: u32,
    attributes: *mut c_void,
    alias: *mut u16,
    username: *mut u16,
}

pub(crate) fn credential_exists(target: &str) -> io::Result<bool> {
    let target = wide(target);
    let mut credential = null_mut();
    // The target is NUL-terminated and the output pointer is writable.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) } == 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(ERROR_NOT_FOUND) => Ok(false),
            _ => Err(error),
        };
    }
    // Release the system buffer without reading or serializing its contents.
    unsafe { CredFree(credential) };
    Ok(true)
}

pub(crate) fn write_credential(target: &str, secret: &str) -> io::Result<()> {
    let mut target_wide = wide(target);
    let mut user_wide = wide("FlashMarkingDown");
    let mut blob: Vec<u8> = secret.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let blob_size = u32::try_from(blob.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "secret is too large"))?;
    let mut credential = Credential {
        flags: 0,
        kind: CRED_TYPE_GENERIC,
        target: target_wide.as_mut_ptr(),
        comment: null_mut(),
        last_written: [0; 2],
        blob_size,
        blob: blob.as_mut_ptr(),
        persist: CRED_PERSIST_LOCAL_MACHINE,
        attributes_count: 0,
        attributes: null_mut(),
        alias: null_mut(),
        username: user_wide.as_mut_ptr(),
    };
    let ok = unsafe { CredWriteW(&mut credential, 0) } != 0;
    let error = (!ok).then(io::Error::last_os_error);
    for byte in &mut blob {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    if let Some(error) = error {
        return Err(error);
    }
    Ok(())
}

pub(crate) fn read_credential(target: &str, allow_bearer: bool) -> io::Result<Option<String>> {
    let target = wide(target);
    let mut pointer = null_mut();
    // CredReadW owns the returned buffer until CredFree, including the credential blob.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut pointer) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let credential = unsafe { &*pointer.cast::<Credential>() };
    let token = if credential.blob_size == 0 {
        None
    } else {
        let blob =
            unsafe { std::slice::from_raw_parts(credential.blob, credential.blob_size as usize) };
        let normalize = |raw: &str| {
            let trimmed = raw.trim_end_matches('\0').trim();
            let key = if allow_bearer {
                super::bearer_token(trimmed).unwrap_or(trimmed)
            } else {
                trimmed
            };
            (!key.is_empty() && key.bytes().all(|b| b.is_ascii_graphic()))
                .then(|| trimmed.to_owned())
        };
        if let Ok(text) = std::str::from_utf8(blob)
            && let Some(token) = normalize(text)
        {
            Some(token)
        } else if blob.len().is_multiple_of(2) {
            let words: Vec<_> = blob
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16(&words)
                .ok()
                .and_then(|text| normalize(&text))
        } else {
            None
        }
    };
    unsafe { CredFree(pointer) };
    Ok(token)
}

pub(crate) fn open_file_default(path: &Path) -> Result<(), String> {
    shell_open(&display_local_path(path))
        .map_err(|_| "无法使用系统默认程序打开该 Markdown 文件".into())
}

pub(crate) fn open_url_default(url: &str) -> Result<(), crate::dto::AppError> {
    let url = super::parse_http_url(url).ok_or_else(|| {
        crate::dto::AppError::invalid("url_open", "请输入有效的 HTTP 或 HTTPS 网址")
    })?;
    shell_open(url.as_str()).map_err(|_| {
        crate::dto::AppError::from_message(
            "OPERATION_FAILED",
            "url_open",
            true,
            "无法通过系统默认浏览器打开网页",
        )
    })
}

fn shell_open(target: &str) -> Result<(), ()> {
    let operation = wide("open");
    let target = wide(target);
    let handle = unsafe {
        ShellExecuteW(
            null_mut(),
            operation.as_ptr(),
            target.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if (handle as usize) <= 32 {
        Err(())
    } else {
        Ok(())
    }
}

pub(crate) fn rename_new_file(from: &Path, to: &Path) -> io::Result<()> {
    let from: Vec<_> = from.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<_> = to.as_os_str().encode_wide().chain([0]).collect();
    // std::fs::rename can replace a concurrent creator's destination on Windows.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn reveal_file_in_explorer(path: &Path) -> Result<(), String> {
    let clean = display_local_path(path);
    std::process::Command::new("explorer.exe")
        .arg(format!("/select,{clean}"))
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

pub(crate) fn open_folder_in_explorer(path: &Path) -> Result<(), String> {
    let clean = display_local_path(path);
    std::process::Command::new("explorer.exe")
        .arg(clean)
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

const WIKRA_PROTOCOL_KEY: &str = r"Software\Classes\wikra";

pub(crate) fn register_wikra_protocol(exe_path: &Path) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let clean_exe = display_local_path(exe_path);
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (root, _) = hkcu
        .create_subkey(WIKRA_PROTOCOL_KEY)
        .map_err(|err| format!("无法写入当前用户协议注册表：{err}"))?;
    root.set_value("", &"URL:Wikra Protocol")
        .map_err(|err| format!("无法写入协议名称：{err}"))?;
    root.set_value("URL Protocol", &"")
        .map_err(|err| format!("无法写入协议标记：{err}"))?;
    let (icon_key, _) = root
        .create_subkey("DefaultIcon")
        .map_err(|err| format!("无法写入协议图标：{err}"))?;
    icon_key
        .set_value("", &format!("\"{clean_exe}\",0"))
        .map_err(|err| format!("无法写入图标路径：{err}"))?;
    let (cmd_key, _) = root
        .create_subkey(r"shell\open\command")
        .map_err(|err| format!("无法写入协议启动命令：{err}"))?;
    cmd_key
        .set_value("", &format!("\"{clean_exe}\" \"%1\""))
        .map_err(|err| format!("无法写入协议启动路径：{err}"))?;
    Ok(())
}

pub(crate) fn unregister_wikra_protocol() -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.delete_subkey_all(WIKRA_PROTOCOL_KEY) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("无法移除当前用户协议注册：{err}")),
    }
}

pub(crate) fn wikra_protocol_status(current_exe: &Path) -> (bool, bool, Option<String>) {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(cmd_key) = hkcu.open_subkey(format!(r"{WIKRA_PROTOCOL_KEY}\shell\open\command")) else {
        return (false, false, None);
    };
    let Ok(command): io::Result<String> = cmd_key.get_value("") else {
        return (false, false, None);
    };
    let target = extract_registered_exe(&command);
    let current = display_local_path(current_exe);
    let matches = target
        .as_deref()
        .is_some_and(|registered| registered.eq_ignore_ascii_case(&current));
    (true, matches, target)
}

fn extract_registered_exe(command: &str) -> Option<String> {
    let trimmed = command.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        let end = rest.find('"')?;
        let exe = rest[..end].trim();
        (!exe.is_empty()).then(|| exe.to_owned())
    } else {
        trimmed
            .split_whitespace()
            .next()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ForegroundWindow {
    handle: isize,
    thread_id: u32,
}

impl ForegroundWindow {
    pub(crate) fn current() -> Option<Self> {
        Self::remember(unsafe { GetForegroundWindow() })
    }

    pub(crate) fn remember(handle: *mut c_void) -> Option<Self> {
        // The tray menu can temporarily activate its invisible owner window.
        if unsafe { IsWindowVisible(handle) } == 0 {
            return None;
        }
        let thread_id = unsafe { GetWindowThreadProcessId(handle, null_mut()) };
        (thread_id != 0).then_some(Self {
            handle: handle as isize,
            thread_id,
        })
    }

    pub(crate) fn restore(self, capture: isize) {
        let target = self.handle as *mut c_void;
        // A completed save must leave alone any app the user has since switched to.
        if unsafe { GetForegroundWindow() } as isize == capture
            && unsafe { GetWindowThreadProcessId(target, null_mut()) } == self.thread_id
            && unsafe { IsWindowVisible(target) } != 0
        {
            unsafe { SetForegroundWindow(target) };
        }
    }
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn CredReadW(
        target: *const u16,
        credential_type: u32,
        flags: u32,
        credential: *mut *mut c_void,
    ) -> i32;
    fn CredWriteW(credential: *mut Credential, flags: u32) -> i32;
    fn CredFree(credential: *mut c_void);
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        hwnd: *mut c_void,
        operation: *const u16,
        file: *const u16,
        parameters: *const u16,
        directory: *const u16,
        show_cmd: i32,
    ) -> *mut c_void;
}

const ERROR_ALREADY_EXISTS: u32 = 183;
const EVENT_MODIFY_STATE: u32 = 0x0002;
const WAIT_OBJECT_0: u32 = 0;
const SINGLE_INSTANCE_MUTEX: &str = "Local\\WikraDesktopSingleInstance";
const SINGLE_INSTANCE_WAKE_EVENT: &str = "Local\\WikraDesktopWakeEvent";

pub(crate) struct SingleInstanceGuard {
    mutex_handle: isize,
    wake_event: isize,
}

impl SingleInstanceGuard {
    /// Returns `Some(guard)` if this process owns the primary desktop instance; returns `None` if
    /// another Wikra process is already running (signaling it to show unless `silent` is true).
    pub(crate) fn acquire_or_wake_existing(silent: bool) -> Option<Self> {
        let mutex_name = wide(SINGLE_INSTANCE_MUTEX);
        let mutex = unsafe { CreateMutexW(null(), 0, mutex_name.as_ptr()) };
        if mutex.is_null() {
            return Some(Self {
                mutex_handle: 0,
                wake_event: 0,
            });
        }
        let already_exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        if already_exists {
            unsafe { CloseHandle(mutex) };
            if !silent {
                let event_name = wide(SINGLE_INSTANCE_WAKE_EVENT);
                let ev = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, event_name.as_ptr()) };
                if !ev.is_null() {
                    unsafe {
                        SetEvent(ev);
                        CloseHandle(ev);
                    }
                }
            }
            return None;
        }
        let event_name = wide(SINGLE_INSTANCE_WAKE_EVENT);
        let wake_event = unsafe { CreateEventW(null(), 0, 0, event_name.as_ptr()) };
        Some(Self {
            mutex_handle: mutex as isize,
            wake_event: wake_event as isize,
        })
    }

    pub(crate) fn spawn_wake_listener(
        &self,
        stop: Arc<AtomicBool>,
        on_wake: impl Fn() + Send + 'static,
    ) -> Option<JoinHandle<()>> {
        if self.wake_event == 0 {
            return None;
        }
        let ev = self.wake_event;
        thread::Builder::new()
            .name("wikra-instance-wake".into())
            .spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    let wait = unsafe { WaitForSingleObject(ev as *mut c_void, 250) };
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if wait == WAIT_OBJECT_0 {
                        on_wake();
                    }
                }
            })
            .ok()
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if self.wake_event != 0 {
            unsafe { CloseHandle(self.wake_event as *mut c_void) };
            self.wake_event = 0;
        }
        if self.mutex_handle != 0 {
            unsafe { CloseHandle(self.mutex_handle as *mut c_void) };
            self.mutex_handle = 0;
        }
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn MoveFileW(from: *const u16, to: *const u16) -> i32;
    fn CreateMutexW(
        security_attributes: *const c_void,
        initial_owner: i32,
        name: *const u16,
    ) -> *mut c_void;
    fn CreateEventW(
        security_attributes: *const c_void,
        manual_reset: i32,
        initial_state: i32,
        name: *const u16,
    ) -> *mut c_void;
    fn OpenEventW(desired_access: u32, inherit_handle: i32, name: *const u16) -> *mut c_void;
    fn SetEvent(handle: *mut c_void) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
    fn CloseHandle(handle: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
    fn IsWindowVisible(window: *mut c_void) -> i32;
    fn SetForegroundWindow(window: *mut c_void) -> i32;
}

#[cfg(test)]
mod tests {
    use super::extract_registered_exe;

    #[test]
    fn extracts_quoted_and_unquoted_protocol_exe_paths() {
        assert_eq!(
            extract_registered_exe(r#""C:\Program Files\Wikra\wikra.exe" "%1""#).as_deref(),
            Some(r"C:\Program Files\Wikra\wikra.exe")
        );
        assert_eq!(
            extract_registered_exe(r"D:\Tools\wikra.exe %1").as_deref(),
            Some(r"D:\Tools\wikra.exe")
        );
        assert_eq!(extract_registered_exe("   "), None);
    }
}
